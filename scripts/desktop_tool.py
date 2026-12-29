"""Identities for one reviewed, unmodified launcher and its private second executable.

The package digest and version are checked before opening either member. Page
digests are input to the kernel build only. They are never trusted from USB.
"""
from pathlib import Path


PARENT = "discord"
NAME = "updater_bootstrap"
PAGES = "updater.pages"
PARENT_PIN = (398_448, "bea0dd247343c7216895784922845716af340d7aa372f00bcfbedf2f5138fb23")
TOOL_PIN = (9_678_384, "1fa17fe714efff36cf0d1c5334d2c4c897a73408c19df0eeb2f1164689ad740a")
TABLE_PIN = (75_616, "d7cdf777f8d45fea45c2f08c4375bb982fbdbc6cfe207cb709f2a5585fd225e3")


def binding(programs, tools):
    """Return the only permitted binding. Never use a caller-supplied relative path."""
    if len(programs) != 1 or programs[0].name != PARENT or len(tools) != 1:
        raise ValueError("expected one approved launcher and one private executable")
    owner, name, source = tools[0]
    if (owner, name) != (PARENT, NAME) or not isinstance(source, Path):
        raise ValueError("unapproved launcher or private executable")
    parent_key = "/programs/" + PARENT
    child_key = parent_key + ".tools/" + NAME
    return (source, child_key), {parent_key: PARENT_PIN, child_key: TOOL_PIN}
