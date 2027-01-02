# Watch from outside through a relay

A server in a closed network has no open port, so nobody can reach it from outside. A relay fixes that. Your server connects out to the relay, and viewers come in through it.

It is off unless you turn it on. There is no account and no speed limit, and anyone can host a relay.

## Turn it on

You need the name of a relay and the invite word from whoever runs it.

1. Create the owner account, if you have not yet.
2. Open Settings, Network, **Watch from outside**.
3. Fill in the relay address and the invite word, then turn on **Use a relay**.
4. Wait for **Ready**, then copy the address.

The address looks like `https://3fk2....relay.example.com`. It is made from a key your server creates once, so it stays the same and nobody else can take it.

Open it in a browser, or type the whole address, with `https://`, into the apps. At home, keep using the server's local address.

Turning it on gets a certificate for that name from [Let's Encrypt](https://letsencrypt.org/repository/). You accept its terms, and the name appears in public certificate logs.

## Who gets in

Everyone who comes through the relay counts as a stranger from outside, whatever address they have.

- They always sign in. **Allowed networks** and the open first start never apply to them.
- A TV cannot ask for a sign-in code from outside. Sign in with a name and password.
- Wrong passwords are slowed down: ten in five minutes from one place, and twenty in fifteen minutes for one account from all of outside. Signing in at home keeps working meanwhile.

Use good passwords. The address is public, so strangers can reach the sign-in screen.

## What the relay can see

The connection is encrypted from the viewer to your server. The relay passes it on as it is and has no key to open it.

It does see your server's name, the addresses of your viewers, and when and how much they watch.

**Only use a relay you trust.** Whoever controls the relay's domain also controls where your server's name leads. They could get a certificate of their own for that name and read what passes. Such a certificate shows up in the public logs, for example on [crt.sh](https://crt.sh), but nothing stops it in advance.

The server keeps its keys in the `Relay` folder of its data folder. Keep that folder private. Losing `server.key` gives the server a new address.

## Run a relay

You need a machine with a public address, port 443 free on it, and a domain.

1. Point both `relay.example.com` and `*.relay.example.com` at the machine.
2. Get a certificate for `relay.example.com`, for example with certbot. It is the only one the relay needs.
3. Build and start it from a copy of this repository:

```sh
docker build -f docker/relay.Dockerfile -t symplex-relay .
docker run -d --name symplex-relay --restart unless-stopped -p 443:443 \
  -v /srv/relay/certs:/certs:ro \
  -e SYMPLEX_RELAY_INVITE='a long word only your friends get' \
  symplex-relay --domain relay.example.com --cert /certs/fullchain.pem --key /certs/privkey.pem
```

The relay runs as user 1000, which must be able to read both files. It picks up a renewed certificate by itself. Give it real files, not certbot's links into `archive`.

Say who may use it, or it does not start:

| Option | Lets in |
|---|---|
| `--invite WORD` | servers that give this word |
| `--allow-key KEY` | the listed servers, by the public key each one logs when it starts |
| `--open` | any server |

Every viewer's traffic goes through your machine, in and out. Check what your host charges for that.

A viewer who stops reading can make the relay hold up to half a megabyte. On a small machine, lower `--connections` to fit its memory.

Every server asks Let's Encrypt for its own certificate under your domain, and Let's Encrypt gives out only 50 new ones a week for one domain. Renewals do not count. For a large relay, ask them for more, or list the domain on the [Public Suffix List](https://publicsuffix.org).

| Option | Default | What it bounds |
|---|---|---|
| `--limit-mbit` | none | speed for each server |
| `--servers` | 1000 | servers at once |
| `--connections` | 4096 | connections at once |
| `--per-address` | 64 | connections at once from one address |
| `--per-server` | 128 | viewer connections at once for one server |
| `--idle-seconds` | 600 | how long a viewer connection may be silent |
