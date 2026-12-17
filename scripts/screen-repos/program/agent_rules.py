"""What counts as an agent account or a commit co-authored by one, shared by screen.py (in
this program) and scripts/github-prs/join."""

import re

TRAILER = re.compile(r"^co-authored-by:\s*(.+)$", re.I | re.M)
AGENTS = ("claude", "copilot", "codex", "cursor", "devin", "jules", "openhands", "aider",
          "gemini", "[bot]", "agent")


def agentish(s):
    """Whether a login, name or trailer looks like an agent's."""
    return any(a in (s or "").lower() for a in AGENTS)
