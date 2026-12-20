---
name: web-research
description: Fetch, verify, and cite web sources with web_fetch and OSINT basics
---
# Web research

1. Start narrow: `dns_lookup` the host; `web_fetch` with `headers_only` to check status/final URL before downloading bodies.
2. Fetch with `web_fetch` (raise `max_bytes` deliberately for long pages; prefer `bash`+`curl` only when you need features fetches lack).
3. For domain trust questions: `whois_lookup` the domain and `ssl_cert_info` the host. Note that expired/odd certs or very new domains are signals, not verdicts.
4. Cross-check important claims on at least two independent sources; record URLs and fetch dates in your answer.
5. Respect robots/rate limits and terms: no login bypass, no paywall circumvention, no hammering small sites — space requests out.
6. Quote sparingly and specifically; paraphrase the rest. Never present fetched text as your own knowledge without attribution.
