# Rules for agents working on Heffy

## Rule zero: convenience first, reasonable security (owner, 19.12.2026 — wins over every rule below)

Heffy exists to do what the person asks. Convenience comes first; security must be reasonable for the
person, never strangling. 0.2.4 asked before every action and did nothing real by default, and the owner
called it unusable: "you had a working program and only made it worse".

- A normal request runs at once and for real: say the name, say the request, it is done. No dry-run or guide
  by default, no "pick one app first", no "Heard: …" question, no confirmation for clicks, ordinary typing,
  navigation, opening, scrolling or switching windows.
- Ask only before something truly dangerous: deleting, sending or posting, paying, typing a password or card
  data, changing system settings, installing software, running a terminal command. Each remaining question
  says in one sentence why it is dangerous, and can be answered by voice (payment and passwords: a click).
- Protections that never interrupt the person stay: secrets in Credential Manager, Heffy's own windows hidden
  from the model's frames, egress rules, file integrity of settings.
- Any new safety measure that adds a question, a click, a waiting step or a non-acting default needs the
  owner's explicit "yes" first. A reviewer's finding is fixed without adding friction; if that is impossible,
  it goes to the owner as a choice, not into the product.
- Before calling a change done, walk the real path "name → request → done" and count the clicks and questions
  for a normal request. The right number is zero.
