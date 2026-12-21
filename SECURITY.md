# Security policy

rustyclean deletes files, so a bug can destroy data. Treat these as security issues:

- anything that deletes, or offers as SAFE, data outside what the selected item describes;
- following a symlink or junction, crossing a mount point or escaping a scan root during deletion;
- anything that lets one local user make rustyclean (especially when run as root or administrator) delete or modify
  another user's files, or run a program they control;
- terminal escape injection or other ways a file name can affect your terminal or output;
- leaking paths or other data from your machine anywhere other than your own terminal and the private
  history log.

A detection rule that is too broad (for example, it flags a folder that holds real user data) is also
serious. If it can delete user data without a REVIEW or CAUTION warning, report it privately.

## Supported versions

Only the latest release receives fixes.

## Reporting a vulnerability

Please **do not open a public issue**. Report it privately through GitHub:
**Security → Advisories → [Report a vulnerability](https://github.com/C15C01337/RustyClean/security/advisories/new)**.

Please include:

- the rustyclean version (`rustyclean --version`), kernel or Windows version, and filesystem;
- the exact command line, and whether you ran it as root or administrator;
- a minimal reproduction, ideally a script that builds the directory layout under a scratch directory and
  runs rustyclean with `--home`, `--tmp`, `--no-docker` and `--dry-run`.

Please leave real paths, user names and file contents from your own machine out of the report.

You can expect a reply within 7 days. Once a fix is released, the advisory will credit you unless you
prefer otherwise.

## Design and past review

The threat model, the safety mechanisms and the findings of the pre-release review are in
[`docs/AUDIT.md`](docs/AUDIT.md). It has a part for 0.1.0 (Linux) and one for the Windows version, added in 0.2.0.
