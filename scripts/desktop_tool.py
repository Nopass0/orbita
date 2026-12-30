"""Identities for reviewed, unmodified applications and their private executables.

The package digest and version are checked before opening either member. Page
digests are input to the kernel build only. They are never trusted from USB.
"""
from dataclasses import dataclass
from pathlib import Path


PARENT = "discord"
NAME = "updater_bootstrap"
PAGES = "updater.pages"
PARENT_PIN = (398_448, "bea0dd247343c7216895784922845716af340d7aa372f00bcfbedf2f5138fb23")
TOOL_PIN = (9_678_384, "1fa17fe714efff36cf0d1c5334d2c4c897a73408c19df0eeb2f1164689ad740a")
TABLE_PIN = (75_616, "d7cdf777f8d45fea45c2f08c4375bb982fbdbc6cfe207cb709f2a5585fd225e3")


@dataclass(frozen=True)
class Pair:
    """An exact executable pair with build-only integrity tables."""

    owner: str
    name: str
    pages: str
    parent_pin: tuple[int, str]
    tool_pin: tuple[int, str]
    table_pin: tuple[int, str]
    owner_table: tuple[str, tuple[int, str]] | None = None


BROWSER = Pair(
    "yandex_browser", "chrome_crashpad_handler", "crashpad.pages",
    (307_981_736, "09ad38a3baa91ca668e28d17e072d199488b698078440ce35b8a4521d342205c"),
    (1_724_304, "6ee7bfa598761dcb3a2fd87444b494de206a279f5ca9c54d0c87133075a4389d"),
    (13_472, "83215fd39691b6d6730bbdd65514d920dac400c33bcc71e2cfe9daa496097315"),
    ("browser.pages", (2_406_112, "5216541750f5f87cb1b21aac5ea424be0584c82ead2e49eea960fa90ba25a9ea")),
)


# A separate code identity. Neither a resource, command, nor Crashpad's helper.
WIDGET = "yandex-widget.so"
WIDGET_PATH = "/programs/" + BROWSER.owner + ".tools/" + WIDGET
WIDGET_PIN = (9_585_568, "4d77d624cd606e265a1ff5b88e0f9c7f5e0fd56b99fe46f8b0fd19458a411883")


def widget_binding(programs, tools, source):
    """Accept one reviewed module only in the verified browser pair."""
    binding(programs, tools)
    if (programs[0].name != BROWSER.owner or not isinstance(source, Path)
            or source.name != WIDGET or source.parent != tools[0][2].parent
            or source.parent != programs[0].parent / (BROWSER.owner + ".tools")
            or ".." in source.parts or source.is_symlink()
            or any(p.is_symlink() for p in source.parents)):
        raise ValueError("unexpected private browser module")
    return source, WIDGET_PATH


def for_owner(owner):
    """Resolve reviewed pairs by the exact on-media executable name."""
    if owner == PARENT:
        return Pair(PARENT, NAME, PAGES, PARENT_PIN, TOOL_PIN, TABLE_PIN)
    if owner == BROWSER.owner:
        return BROWSER
    raise ValueError("unapproved program owner")


def binding(programs, tools):
    """Return the fixed paths for a single selected pair."""
    if len(programs) != 1 or len(tools) != 1:
        raise ValueError("expected one approved launcher and one private executable")
    pair = for_owner(programs[0].name)
    owner, name, source = tools[0]
    if (owner, name) != (pair.owner, pair.name) or not isinstance(source, Path):
        raise ValueError("unapproved launcher or private executable")
    parent_key = "/programs/" + pair.owner
    child_key = parent_key + ".tools/" + pair.name
    return (source, child_key), {parent_key: pair.parent_pin, child_key: pair.tool_pin}
