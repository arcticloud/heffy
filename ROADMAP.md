# Heffy roadmap

This roadmap comes from the open issues in this repository. The groups follow the priority labels: **Now** holds `priority: p0`, **Next** holds `priority: p1`, and **Later** holds `priority: p2`. There are no dates or promised deadlines here. The open issue list is the source of truth.

See [CONTRIBUTING.md](CONTRIBUTING.md) for what the labels mean and how to pick an issue.

## Now

These issues block the next release or the core promise.

- [#1 P0: Exclude Heffy's own chime and other own sounds from the 'sound is playing' verdict](https://github.com/arcticloud/heffy/issues/1) (`priority: p0`, `bug`, `area: agent`, `size: M`)
- [#2 P0: Make acting mode (drive) the default with one-time consent and profile migration](https://github.com/arcticloud/heffy/issues/2) (`priority: p0`, `enhancement`, `area: agent`, `area: ux`, `size: M`)
- [#3 P0: One request, one action - do not launch the same app twice](https://github.com/arcticloud/heffy/issues/3) (`priority: p0`, `bug`, `area: agent`, `size: M`)
- [#4 Make Authenticode signing mandatory for Windows releases](https://github.com/arcticloud/heffy/issues/4) (`priority: p0`, `help wanted`, `area: installer`, `area: trust`, `size: M`, `needs-owner-decision`, `security`)
- [#11 Implement an exactly-once task action ledger](https://github.com/arcticloud/heffy/issues/11) (`priority: p0`, `help wanted`, `area: agent`, `size: L`, `security`)

## Next

These issues are important for the next milestone.

- [#5 Add installer preflight and stable compatibility / error reasons](https://github.com/arcticloud/heffy/issues/5) (`priority: p1`, `help wanted`, `area: installer`, `area: diagnostics`, `size: M`)
- [#6 Add 'Export diagnostics' bundle with redacted local logs](https://github.com/arcticloud/heffy/issues/6) (`priority: p1`, `help wanted`, `good first issue`, `area: diagnostics`, `size: S`)
- [#7 Add an explicit settings schema version and generic migrations](https://github.com/arcticloud/heffy/issues/7) (`priority: p1`, `help wanted`, `area: agent`, `size: S`, `security`)
- [#8 Add Russian UI localization for onboarding, consent and errors](https://github.com/arcticloud/heffy/issues/8) (`priority: p1`, `help wanted`, `good first issue`, `area: ux`, `area: i18n`, `size: M`)
- [#9 Add a Windows test stand recipe and smoke script](https://github.com/arcticloud/heffy/issues/9) (`priority: p1`, `help wanted`, `good first issue`, `area: dx`, `size: S`, `needs-windows-hw`)
- [#10 Refresh CONTRIBUTING, PR template, issue templates and public roadmap](https://github.com/arcticloud/heffy/issues/10) (`priority: p1`, `documentation`, `help wanted`, `good first issue`, `area: dx`, `size: S`)
- [#12 Build a unified timeline of Heffy's own audio spans](https://github.com/arcticloud/heffy/issues/12) (`priority: p1`, `help wanted`, `area: agent`, `size: M`)
- [#13 Add update retry/backoff and a fallback release mirror](https://github.com/arcticloud/heffy/issues/13) (`priority: p1`, `help wanted`, `area: installer`, `area: trust`, `size: M`)
- [#14 Add a signed runtime config for channels, staged rollout and kill switch](https://github.com/arcticloud/heffy/issues/14) (`priority: p1`, `help wanted`, `area: agent`, `area: trust`, `size: L`, `needs-owner-decision`, `security`)

## Later

These issues are useful later.

- [#15 Add update result inventory and a repair/rollback status view](https://github.com/arcticloud/heffy/issues/15) (`priority: p2`, `help wanted`, `good first issue`, `area: installer`, `area: diagnostics`, `size: M`)
- [#16 Decide and implement optional opt-in diagnostics telemetry (local-first)](https://github.com/arcticloud/heffy/issues/16) (`priority: p2`, `help wanted`, `area: diagnostics`, `size: M`, `needs-owner-decision`, `security`)
