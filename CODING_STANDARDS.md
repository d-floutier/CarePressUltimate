# Coding standards

Ces règles valent pour les humains comme pour les agents de l'usine. Le
reviewer (`agent-review.yml`) cite chaque règle par son titre.

## Behaviour lives in a deep module, not in a Tauri command

A Tauri command in `lib.rs` only wires: it reads its arguments, calls one
module, and turns the result into what the front expects. The rules live in a
Rust module behind a small interface. `run_maintenance` once held the whole
history and notification logic, and a failed run then reached neither.

## Test through the module's interface

Tests call the module the way its callers do. A pure helper extracted only so
it can be tested, while the bug sits in how it is called, does not count as
coverage. If a behaviour cannot be reached through the interface, the module
is the wrong shape: change the module, not the test.

## Accept dependencies, do not reach for them

A module that needs SSH, the filesystem, the clock or a base directory takes
it as an argument (a trait such as `RemoteWp`, a path), so a test can pass a
fake or a temporary directory. Reading `WP_MAINT_DIR` or `HOME` deep inside a
module forces tests to mutate the process environment behind a global mutex.

## One adapter is a hypothetical seam

Introduce a trait only when something varies across it: SSH in production and
a scripted fake in tests is two adapters, and justifies the seam. A trait with
a single implementation and no test double is indirection.

## Name things in GLOSSARY.md's words

Types, functions, tests, issue titles and commit messages use the terms in
`GLOSSARY.md` (Site, Maintenance run, Dry run, Step, Outcome, Warning, Backup,
Report, Mail draft) and avoid the synonyms it lists. A concept the glossary
does not name yet gets added there in the same change.

## Return a typed result across the Tauri seam

The front never infers meaning from the text of an error. A command that has
several outcomes returns a tagged enum (`serde(tag = "kind")`) mirrored in
`types.ts`. The front once detected a cancelled run with
`errMsg.includes("annulée")`.

## One source of truth for what a run does

The list of Steps exists once. The Dry run, the live run and the step count
shown in the UI are all derived from it, never written out a second time. The
old dry run was a hand-written copy and announced commands the run never sent.

## Never commit real client data

`config/sites.conf` holds real hosts, SSH users and client e-mails, and stays
out of git. Tests and examples use fictitious values on `example.com`,
`example.org` and `example.net`. This repository is public.

## Files other programs read change compatibly

`config/sites.conf` is sourced by `bin/wp-maintenance.sh`, and
`run_history.json` and the files under `~/wp-maintenance` already exist on
installed machines. A format change keeps reading the old format, and says so
in a test. Values written into `sites.conf` are escaped for bash.

## Quote what goes to the shell, escape what goes to HTML

Every value interpolated into a remote command goes through `shell_quote`.
Every value interpolated into a Report goes through `html_escape`. Site
fields come from a form and are not trusted.

## User-facing text is French, code is English

Messages, notifications, Reports and Mail drafts are in French. Identifiers,
comments and test names are in English.

## A comment explains why

Name and extract until a comment is unnecessary. A comment earns its place
only for a _why_ the code cannot express: a constraint, a decision, a link to
the ADR behind it.
