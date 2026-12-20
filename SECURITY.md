# Security Policy

## Supported Versions

| Version | Supported |
| ------- | --------- |
| main    | Yes       |

This project has not yet published stable releases to crates.io. All code on
`main` should be considered pre-release. We still take security seriously and
will address reported issues promptly.

## Reporting a Vulnerability

Email [git@effortlesssteven.com](mailto:git@effortlesssteven.com) privately.
**Keep vulnerability details out of public issues and pull requests.**

Include the following details when available.

- The affected Adze version or commit and platform
- A description of the issue, its potential impact and estimated severity
- Steps to reproduce it
- Relevant logs or error messages with credentials and personal data removed

## Response Timeline

- **Acknowledgment**: Within 72 hours
- **Initial assessment**: Within one week
- **Fix or mitigation**: Depends on severity, but we aim for patches within 30 days for critical issues

## Scope

The following are in scope for security reports:

- Memory safety issues in parsing (buffer overflows, use-after-free)
- Denial of service through crafted grammars or input
- Unsafe FFI boundary issues
- Build-time code execution vulnerabilities

## Disclosure

We follow coordinated disclosure. We will work with you on a timeline for
public disclosure and credit you in the advisory (unless you prefer otherwise).
