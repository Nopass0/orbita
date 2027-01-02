"""Fixed groups of calls admitted during the original client's startup."""
import desktop_failure as detail


COUNTS = ("seqpacket_pairs", "passcred_options", "children", "after_build_info",
          "vfork", "descendants", "exec_accepted", "exec_rejected", "exit_group")
ROLES = ("accepted_roles", "rejected_roles")
FIRST = ("owner_failure", "setup_failure", "exec_errno")


def parse(text, primary, calls):
    opened = primary.get("origin_assets", {}).get("open", ())
    if "app_archive" not in opened:
        raise ValueError("process launch outside application archive scope")
    fields = text.split("/")
    if len(fields) != 16:
        raise ValueError("invalid process launch length")
    numbers = [detail.number(word, 512 if i == 13 else 435 if i == 11 else 255)
               for i, word in enumerate(fields)]
    (pairs, credentials, children, late, vfork, descendants, accepted, rejected, exits,
     loaded, failed, owner, owner_error, setup, setup_error, exec_error) = numbers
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
        result[key] = [role or "unclassified" for i, role in enumerate(detail.EXEC_TARGETS)
                       if mask & (1 << i)]
    for key, number, error in (("owner_failure", owner, owner_error),
                               ("setup_failure", setup, setup_error)):
        if error:
            result[key] = dict(number=number, errno=error)
    if exec_error:
        result["exec_errno"] = exec_error
    return result


def history(current, previous):
    old = previous.get("process_launch")
    new = current.get("process_launch")
    if old is None:
        if new is not None and "app_archive" in previous.get("origin_assets", {}).get("open", ()):
            raise ValueError("mixed process launch formats")
        return
    if (new is None or any(new[key] < old[key] for key in COUNTS)
            or any(not set(old[key]).issubset(new[key]) for key in ROLES)
            or any(key in old and new.get(key) != old[key] for key in FIRST)):
        raise ValueError("inconsistent process launch history")
