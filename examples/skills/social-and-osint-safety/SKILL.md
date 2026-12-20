---
name: social-and-osint-safety
description: Guardrails for OSINT lookups and social-media connectors (public data, confirm before posting)
---
# Social & OSINT safety

## OSINT
- Public information about systems, domains, and public figures only. No private individuals' personal data, no credential/token hunting, no stalking/harassment enablement.
- Verify with at least two sources; note uncertainty and timestamps. `dns_lookup`/`whois_lookup`/`ssl_cert_info` describe infrastructure — they do not identify people.
- Do not port-scan or probe third parties beyond a normal DNS/WHOIS/TLS handshake.

## Social posting
- Post only through configured connectors (`telegram_send`, `mastodon_post`, or your own plugins) and only with `confirm: true` after the user has seen the exact text.
- Draft first, show the user, then post. Never impersonate, never astroturf, never spam.
- Respect each platform's terms and API rules; unofficial connectors are your responsibility to keep within them.
- If a connector reports `not configured`, stop and say so — do not improvise credentials or scrape logged-in sessions.
