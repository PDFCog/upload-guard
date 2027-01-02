# Security policy

## Reporting a vulnerability

Please do not open a public issue for a security problem.

Report it through [private vulnerability reporting](https://github.com/PDFCog/upload-guard/security/advisories/new)
on GitHub, or by email to <contact@pdfcog.com> with "upload-guard security" in the subject.

Include what you found, a file or input that shows it, and the version you used. We aim to answer within
three working days and to release a fix for a confirmed problem within thirty days. We will credit you in
the release notes unless you prefer otherwise.

## Supported versions

Fixes are released for the latest published version.

## What to keep in mind when using upload-guard

- **A file that gets around a check is a security problem.** If a file with a macro, a formula that runs a command, a
  link to an outside server or an archive bomb comes back as `safe`, report it as above, with the file.
- **It is a structural check, not an antivirus.** It reads what a file contains and refuses known risky content. It does
  not detect malware by signature and does not prove a file is harmless; see "What it does not do" in the README.
- **Set limits.** Keep `limits.maxFileBytes` tight. In Node, checks run on a background thread with a time limit;
  in browsers and edge runtimes there is no time limit.
- **The library makes no network requests** and writes no files. The `mcp` mode reads only the paths it is given.
