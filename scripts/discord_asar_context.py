"""Bounded lexical checks in an already pinned application main entry."""
import re


# Only public names in the source. No Javascript execution, arbitrary
# identifiers, matches, source snippets or archive offsets are returned.
SYSTEM_API = (
    "networkInterfaces", "userInfo", "homedir", "hostname", "cpus", "totalmem", "freemem",
    "availableParallelism", "getSystemMemoryInfo", "getSystemVersion", "getCPUUsage",
    "getLocale", "getLocaleCountryCode", "getPreferredSystemLanguages", "getSystemLocale",
    "getPathForFile", "getuid", "getgid", "getgroups", "geteuid", "getegid",
)
ANCHORS = (
    "networkInterfaces", "userInfo", "cpus", "getSystemVersion", "whenReady",
    "build_info.json", "blackbox", "crashReporter", "requestSingleInstanceLock",
    "updater.node", "globalPaths", "_resolveFilename", "moduleDataPath",
    "modulesPath", "discord_desktop_core",
)
WORDS = (*ANCHORS, "appData", "userData", "resourcesPath", "logs", "crashDumps",
         "getAppPath", "getPath", "getVersion", "setPath",
         "platform", "releaseChannel", "settings.json", "existsSync", "mkdirSync",
         "readFileSync", "writeFileSync", "appendFileSync", "openSync", "realpathSync",
         "readFile", "writeFile", "createWriteStream", "start", "isReady",
         "ready", "second-instance", "showErrorBox", "showMessageBox", "BrowserWindow",
         "join", "resolve", "push", "unshift", "splice", "require", "paths",
         "_nodeModulePaths", "_resolveLookupPaths", "node_modules", "modules",
         "package.json", "installed.json", "index.js", "core.asar", "app.asar",
         "XDG_CONFIG_HOME", "DISCORD_USER_DATA_DIR",
         *(name for name in SYSTEM_API if name not in ANCHORS))
LIMIT = 32


def pattern(words):
    parts = []
    for word in words:
        file_like = "." in word or "-" in word or word in ("discord_desktop_core", "node_modules", "modules")
        neighbor = rb"[A-Za-z0-9_$\x80-\xff.-]" if file_like else rb"[A-Za-z0-9_$\x80-\xff]"
        spelling = re.escape(word.encode("ascii"))
        parts.append(rb"(?<!" + neighbor + rb")" + spelling + rb"(?!" + neighbor + rb")")
    return re.compile(b"|".join(parts))


ANCHOR = pattern(ANCHORS)
NAME = pattern(WORDS)


def nearby(entry):
    # Bound work even if the entry contains a repeated diagnostic name.
    sites = {name: [] for name in ANCHORS}
    for match in ANCHOR.finditer(entry):
        group = sites[match.group().decode("ascii")]
        if len(group) <= LIMIT:
            group.append(match.span())
    result = {}
    for name, spans in sites.items():
        if not spans:
            continue
        close, wider = set(), set()
        for start, end in spans[:LIMIT]:
            # Include a lookahead byte, so the boundary cannot manufacture
            # a whole word by cutting off a longer identifier.
            for token in NAME.finditer(entry, max(0, start - 768), min(len(entry), end + 769)):
                distance = max(start - token.end(), token.start() - end)
                if 0 <= distance <= 768:
                    (close if distance <= 96 else wider).add(token.group().decode("ascii"))
        result[name] = dict(sites=min(len(spans), LIMIT), clipped=len(spans) > LIMIT,
                            close=[key for key in WORDS if key in close and key != name],
                            wider=[key for key in WORDS if key in wider - close and key != name])
    # The fixed site comes from the independent Linux error window for
    # this exact release. V8 columns use UTF-16 code units, starting at 1.
    if "discord_desktop_core" in result:
        row = bytes(entry).split(b"\n", 10)
        if len(row) >= 10:
            try:
                units = row[9].decode("utf-8").encode("utf-16-le")
                point = len(units[:2 * 14535].decode("utf-16-le").encode("utf-8"))
            except UnicodeError:
                return result
            if len(units) >= 2 * 14536:
                words = {m.group().decode("ascii") for m in NAME.finditer(
                    row[9], max(0, point - 96), min(len(row[9]), point + 97)) if m.end() <= point + 96}
                result["reference_site"] = [key for key in WORDS if key in words]
    return result
