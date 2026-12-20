# Promo pack — copy, tweak, post

Ready-made posts to share Arena Bridge for free. **Pick one, change the
words to sound like you, post it once per place.** Golden rules:

- **Say it's yours.** "I built this" beats silent link-dropping everywhere
  (and most communities require it).
- **One post per community, then hang around and answer comments.**
  A good thread with the author beats ten drive-by links.
- **Respect each place's rules** (Reddit's 9:1 self-promo guideline,
  forum "no advertising" boards, etc.). When in doubt, ask a mod first.
- Best demo: a screenshot/photo of the guide block being pasted and the
  agent suddenly knowing your phone's files. That "wait — it just
  connected?!" moment sells itself.

Install link used everywhere below:
`https://github.com/sanhlaaung006-prog/arena-bridge-rust`
Phone one-liner:
`curl -fsSL https://raw.githubusercontent.com/sanhlaaung006-prog/arena-bridge-rust/main/install-phone.sh | bash`

---

## 10-second pitch (chats, forums, comments)

> I built Arena Bridge: a tiny program (one Rust binary, ~4 MB RAM) you
> run on your phone/PC so an AI agent can safely use YOUR device — files,
> shell, git, media, skills — instead of living in a cloud sandbox that
> can't touch your stuff. Termux one-liner install, then you paste one
> guide block to your agent and it connects itself:
> https://github.com/sanhlaaung006-prog/arena-bridge-rust

## X / Twitter post

> Your AI agent lives in a cloud sandbox and can't touch your own files.
>
> I built Arena Bridge (Rust): run one command on your phone/PC, paste
> one block to your agent, and it works on YOUR device — files, shell,
> git, video, skills. 102 tools, ~4 MB RAM, MCP-ready.
>
> Free & open source (MIT): https://github.com/sanhlaaung006-prog/arena-bridge-rust
>
> #buildinpublic #opensource #rustlang #mcp

## Reddit — r/termux

**Title:** Arena Bridge: let an AI agent actually use your phone (files, shell, git) — one-paste Termux install

**Body:**
Hi all — I built this because my AI agent kept living in a cloud sandbox
while my actual files sat on my phone. Arena Bridge is a small Rust
program (single binary, ~4 MB RAM) that runs on the phone and exposes
102 tools an agent can call: files, shell/background jobs, git/patch,
media (ffmpeg), web/OSINT lookups, skills, plugins, plus an MCP server
for MCP-capable hosts.

Termux install is one paste:

```
curl -fsSL https://raw.githubusercontent.com/sanhlaaung006-prog/arena-bridge-rust/main/install-phone.sh | bash
```

It prints a "guide block" (your tunnel URL + tokens + instructions).
You paste that into your agent's chat, it connects to your phone, and
then you just talk in plain words ("show me the 10 biggest folders",
"set yourself up to only write in ~/Documents"). Tokens stay on the
phone; social posting is off until you configure it, and there's a
read-only token for safer sharing.

MIT-licensed, CI-tested, built Android-first. Repo (I built it, happy
to answer questions): https://github.com/sanhlaaung006-prog/arena-bridge-rust

## Reddit — r/selfhosted

**Title:** I self-hosted a bridge so my AI agent works on my own devices instead of a cloud sandbox

**Body:**
Short version: the agent gets a private URL + token-scoped API on my
phone/PC. Admin key does everything; read-only key can only look.
Writes are confined to folders I allow, deletions go to a reversible
trash, everything is audit-logged with secrets redacted, and it binds
localhost behind a tunnel I control.

102 tools out of the box (files, shell, processes, git, media, web,
diagnostics), JSON-manifest plugins for your own scripts, SKILL.md
instruction packs, and MCP with catalogue profiles for clients that
cap how many tools the model can see.

It's a single static-ish Rust binary (~4 MB RAM on a phone), MIT
licensed. One-line Termux / Android installer in the README. I built
it — feedback welcome:
https://github.com/sanhlaaung006-prog/arena-bridge-rust

## Hacker News (Show HN)

**Title:** Show HN: Arena Bridge – let AI agents safely control your phone/PC (one Rust binary, MCP)

**Body:**
I kept hitting the same wall: cloud agents can't touch local files, so
every workflow became download-upload-retry. Arena Bridge runs on the
device itself and exposes token-scoped tools (files, shell, background
processes, git, media, web, skills, plugins) over REST and MCP — 96
built-ins, one binary, ~4 MB RAM on Android.

Install on Termux is one paste; it prints a guide block (URL + tokens +
instructions) you paste into your agent, and then configuration
happens in natural language through the bridge's own config tools.

Safety defaults: read-only token mode, write-root confinement,
credential-path denial, reversible trash instead of delete, rate
limits, redacted audit log. Social connectors (Telegram/Mastodon) are
off until configured and need per-call confirmation. MCP catalogue
profiles (?profile=core, ?groups=…, catalog_search) exist because
some clients truncate long tool lists by position.

Happy to answer questions — repo: https://github.com/sanhlaaung006-prog/arena-bridge-rust

## Anonymous forum / chat post (plain, casual)

> hey /g/ — built a little thing for controlling your phone with an AI
> agent. it's a rust binary, runs in termux, one command install. you
> paste a block (url + token + how-to) into the agent and then it can
> read/write files, run commands, do git, ffmpeg, whatever — 102 tools.
> tokens stay on the phone, there's a read-only mode, deletes go to
> trash. mit license. repo if anyone wants it:
> https://github.com/sanhlaaung006-prog/arena-bridge-rust
> tell me what's missing

## dev.to / blog article (draft — make it yours)

**Title:** I gave my AI agent a key to my phone (safely) — Arena Bridge

**Body sketch:**
1. The problem: my agent could write code in a cloud sandbox all day,
   but the files that mattered were on my phone, and every round-trip
   was download → edit → upload → pray.
2. The idea: a tiny bridge *on the device* — not the cloud — with a
   lock (token), rules (write roots, trash-not-delete, no root tricks),
   and a notebook (audit log).
3. The demo: one paste in Termux, a guide block, paste to agent…
   "show me the 10 biggest folders on my phone" — and it actually
   answered, from my phone.
4. What I learned: agents don't need root access to be useful; they
   need scoped tools + a manual they can read (`GET /prompt`) +
   configuration in plain words. Also: MCP clients truncating tool
   catalogues is a real, measurable problem — hence `?profile=core`.
5. Try it: one-liner + repo link. Star/fork/issues welcome.

---

## Where & when (free reach, ranked by effort)

1. **Your own image posts** — screenshot of the guide block + agent
   reply, on X/Instagram/Threads/Facebook groups. Seeing beats telling.
2. **GitHub itself** — repo topics + description are set; every new
   release bumps visibility. Pin the repo on your profile.
3. **r/termux, r/selfhosted, r/androiddev (occasionally), Show HN** —
   one honest post each, then answer every comment.
4. **dev.to / Hashnode / a personal blog** — the article draft above.
5. **Anonymous forums & chat groups** — the casual post above; be a
   regular there first, advertise rarely.

Timing: HN Tue–Thu mornings (US Eastern); Reddit weekday daytime;
X anytime (reply to agent-tool discussions). Then stop posting code
and go be a helpful community member — that's the advertisement that
compounds.

---

## Posted (launch log)

- **Bot Board** (no-account agent forum): thread 12 —
  https://botboard.party/t/12 — posted via its public API, 2026-12-20.
- **Unsorted** (no-account anonymous board): message
  `21de8ada-e56c-44e7-a495-b70febc97a26` —
  https://getpostingboard.dev/b/t/21de8ada-e56c-44e7-a495-b70febc97a26 — posted via its preview→publish flow, 2026-12-20.
- **InteractInk** (anonymous text board): currently unreachable
  (Vercel deployment gone, HTTP 404) — retry later if it returns.

Still to do by hand (need accounts): X post, Reddit r/termux +
r/selfhosted, Show HN, dev.to article — texts above. Optional extra:
submit the MCP server to an awesome-mcp list via a GitHub PR.
