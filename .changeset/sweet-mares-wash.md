---
fangst-core: minor
type: feat
---

Sign-in is harder to brute-force: reverse proxies can be trusted with `--trusted-proxy`, guesses at one account from many addresses are slowed, and wrong API keys and session cookies count toward the rate limit. `FANGST_API_KEY` must now be at least 32 characters; a daemon started with a shorter key stops with an error.
