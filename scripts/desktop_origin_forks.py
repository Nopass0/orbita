"""Fixed groups of calls admitted during the original client's startup."""
import desktop_failure as detail


COUNTS = ("seqpacket_pairs", "passcred_options", "children", "after_build_info",
          "vfork", "descendants", "exec_accepted", "exec_rejected", "exit_group")
ROLES = ("accepted_roles", "rejected_roles")
FIRST = ("owner_failure", "setup_failure", "exec_errno")


LEADER = ("leader_children", "leader_after_build_info", "leader_threads_after_build_info")
PEERS = ("other_accepted_roles", "other_rejected_roles", "after_self_link_accepted",
         "after_self_link_rejected")
SIGNALS = ("kill", "stop", "mask_size", "high_word", "other")
IPC = ("other_netlink", "route_open", "route_unsupported", "route_error",
       "seqpacket_created", "seqpacket_error", "passcred_applied", "passcred_error")
# One separator and a decimal byte appended to an existing receipt.
IPC_LIMIT = 4


def _roles(mask):
    return [role or "unclassified" for i, role in enumerate(detail.EXEC_TARGETS) if mask & (1 << i)]


def _more(result, numbers, primary, calls, owner_calls, child_calls, opened):
    (leader, late, threads, signals, setup, error, accepted, rejected,
     self_accepted, self_rejected, other_errno) = numbers
    first = result.get("setup_failure")
    action = first == dict(number=13, errno=22)
    other = dict(number=setup, errno=error) if error else None
    if (leader > result["children"] or late > min(leader, result["after_build_info"])
            or threads and "build_info" not in opened
            or owner_calls + threads > primary["seen"]
            or owner_calls + threads + child_calls + accepted.bit_count() + rejected.bit_count() > calls
            or signals >= 1 << len(SIGNALS) or signals and first is None or action and not signals
            or setup in (59, 322) or setup and not error
            or (not action or not signals & 3) and first != other
            or signals & ~3 and other is None
            or self_accepted & ~accepted or self_rejected & ~rejected
            or bool(rejected) != bool(other_errno)):
        raise ValueError("inconsistent process launch follow-up")
    result.update(zip(LEADER, (leader, late, threads), strict=True))
    result["rejected_signal_actions"] = [name for i, name in enumerate(SIGNALS) if signals & (1 << i)]
    for name, mask in zip(PEERS, (accepted, rejected, self_accepted, self_rejected), strict=True):
        result[name] = _roles(mask)
    if other:
        result["other_setup_failure"] = other
    if other_errno:
        result["other_exec_errno"] = other_errno


def _ipc(result, mask, primary, opened):
    minimum = result["leader_children"] + result["leader_threads_after_build_info"] + mask.bit_count()
    if (mask and "build_info" not in opened or minimum > primary["leader"]
            or mask & 16 and not result["seqpacket_pairs"]
            or mask & 64 and not result["passcred_options"]
            or mask & (32 | 128) and "owner_failure" not in result):
        raise ValueError("inconsistent primary IPC results")
    result["leader_ipc_after_build_info"] = [name for i, name in enumerate(IPC) if mask & (1 << i)]


def parse(text, primary, calls):
    opened = primary.get("origin_assets", {}).get("open", ())
    if "app_archive" not in opened:
        raise ValueError("process launch outside application archive scope")
    fields = text.split("/")
    if len(fields) not in (16, 27, 28):
        raise ValueError("invalid process launch length")
    numbers = [detail.number(word, 512 if i in (13, 20) else 435 if i == 11 else 255)
               for i, word in enumerate(fields)]
    (pairs, credentials, children, late, vfork, descendants, accepted, rejected, exits,
     loaded, failed, owner, owner_error, setup, setup_error, exec_error) = numbers[:16]
    owner_calls = pairs + credentials + children + bool(owner_error)
    child_calls = descendants + accepted + rejected + exits + bool(setup_error)
    if (owner_calls > primary["seen"] or owner_calls + child_calls > calls
            or max(late, vfork) > children or late and "build_info" not in opened
            or child_calls and not children
            or max(children, descendants) < 255 and accepted + exits > children + descendants
            or owner not in (0, 53, 54, 56, 57, 58, 435) or bool(owner) != bool(owner_error)
            or setup in (59, 322) or setup and not setup_error
            or bool(rejected) != bool(exec_error)
            or any(bool(count) != bool(mask) or mask.bit_count() > count
                   for count, mask in ((accepted, loaded), (rejected, failed)))):
        raise ValueError("inconsistent process launch")
    result = dict(zip(COUNTS, numbers[:len(COUNTS)], strict=True))
    for key, mask in zip(ROLES, (loaded, failed), strict=True):
        result[key] = _roles(mask)
    for key, number, error in (("owner_failure", owner, owner_error),
                               ("setup_failure", setup, setup_error)):
        if error:
            result[key] = dict(number=number, errno=error)
    if exec_error:
        result["exec_errno"] = exec_error
    if len(fields) >= 27:
        extra = numbers[27] if len(fields) == 28 else 0
        # Successful pairs and passcred calls, plus the first owner failure,
        # are already counted. Distinct netlink outcomes need distinct calls.
        owner_calls += (extra & 15).bit_count() + max(0, (extra & (32 | 128)).bit_count() - 1)
        _more(result, numbers[16:27], primary, calls, owner_calls, child_calls, opened)
        if len(fields) == 28:
            _ipc(result, extra, primary, opened)
    return result


def history(current, previous):
    old = previous.get("process_launch")
    new = current.get("process_launch")
    if old is None:
        if new is not None and "app_archive" in previous.get("origin_assets", {}).get("open", ()):
            raise ValueError("mixed process launch formats")
        return
    if new is None or ("leader_children" in old) != ("leader_children" in new):
        raise ValueError("mixed process launch history")
    counts, masks, first = COUNTS, ROLES, FIRST
    if "leader_children" in old:
        counts += LEADER
        masks += (*PEERS, "rejected_signal_actions")
        first += ("other_setup_failure", "other_exec_errno")
    ipc = "leader_ipc_after_build_info"
    if (ipc in old) != (ipc in new):
        raise ValueError("mixed primary IPC formats")
    if ipc in new:
        masks += (ipc,)
        if len(set(new[ipc]) - set(old[ipc])) > current["leader"] - previous["leader"]:
            raise ValueError("inconsistent primary IPC history")
    if (any(new[key] < old[key] for key in counts)
            or any(not set(old[key]).issubset(new[key]) for key in masks)
            or any(key in old and new.get(key) != old[key] for key in first)):
        raise ValueError("inconsistent process launch history")
