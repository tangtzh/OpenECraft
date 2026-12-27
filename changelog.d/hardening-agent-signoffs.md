- **Releases and safety sign-offs stay with a person:** scripts, plugins and AI agents can no longer release a revision,
  change or delete a released one, accept a finding of a safety check, sign the inspection report or enter its OK and Not
  OK answers, or take a protection off. They still prepare: a draft of the next revision, measured values, and suggestions
  a person confirms in the check settings. Nothing changes for people in the editor.
- **What programs may change of the check settings** is a setting of the project (*Check settings › Programs and AI
  agents*): everything (the default), only suggestions for safety checks, lower performance levels of safety functions and rule sets, or only suggestions. Every change
  a program makes is recorded with the value before, and the *Revisions* pane lists them before the next release.
- **For existing scripts:** `accept_message` for safety findings, `inspection_report` with names, answers, limits or a signature,
  `edit_revision` and `delete_revision` of a released revision, `set_protection` with `off`, the project's `revision` once something is released, and
  `start_revision` in a project without a released revision now fail with the error kind `refused` when no terminal is
  attached. At a terminal the command line asks and runs them after `yes`. A script that accepts other findings has to
  leave out `user`: the acceptance names the program.
