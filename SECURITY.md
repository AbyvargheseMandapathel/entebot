# Security policy

KochuKunj runs agents that can read and write files on your machine, so please report problems privately.
Use GitHub's **Report a vulnerability** (Security tab) on this repository instead of a public issue.

Design notes: the server binds to loopback only and has no authentication yet, so do not expose it
to a network. Agents run in their own workspace folder, but "Full access" auto-approves tool calls.
