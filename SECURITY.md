# Security

Report suspected vulnerabilities using GitHub's private vulnerability
reporting for this repository when enabled. If that option is unavailable,
email help@whagons.com. Do not include API keys or customer data in public
issues or pull requests.

CLI and MCP requests act as the logged-in Whagons user. An MCP client can
read or change anything that user is permitted to access through the API.
Connect only AI applications you trust and revoke unused keys in Whagons
Settings, Integrations, API keys.

Local profiles contain API keys. Do not commit or share your configuration
file, environment files, live-test output, screenshots or recordings.
Before publishing changes, scan both the working tree and Git history:

```sh
gitleaks dir --redact .
gitleaks git --redact --log-opts=--all .
```
