#!/bin/sh
# One-command install of the Puppeteer relay (Docker Compose + Caddy). See docs/user/remote-relay.md.
# The token is printed once at the end and kept only in .env (mode 600): never pass it on a
# command line or write it to a log, so it does not show up in `ps` or in log files.
set -eu

PLACEHOLDER_TOKEN=change-me-to-a-strong-random-secret

usage() {
	cat <<'EOF'
Usage: ./install.sh [--email you@example.com] [--rotate-token] [relay.example.com]

Builds and starts the relay and its web page on this server, gets an HTTPS
certificate for the domain, then prints the Relay URL and the token to enter
in Puppeteer. Run it again to upgrade: the token and certificate are kept.

  --email ADDRESS   Email for Let's Encrypt notices (optional)
  --rotate-token    Make a new token (every computer must then enter it again)
  -h, --help        Show this help
EOF
}

fail() {
	printf 'install.sh: %s\n' "$1" >&2
	exit 1
}

usage_error() {
	printf 'install.sh: %s\n\n' "$1" >&2
	usage >&2
	exit 2
}

domain=
email=
email_given=0
rotate=0
while [ $# -gt 0 ]; do
	case $1 in
	-h | --help)
		usage
		exit 0
		;;
	--email)
		[ $# -ge 2 ] || usage_error "--email needs an address"
		email=$2
		email_given=1
		shift 2
		;;
	--rotate-token)
		rotate=1
		shift
		;;
	-*) usage_error "unknown option: $1" ;;
	*)
		[ -z "$domain" ] || usage_error "only one domain, got '$domain' and '$1'"
		domain=$1
		shift
		;;
	esac
done

# Run next to docker-compose.yml, wherever the script is called from.
cd "$(dirname "$0")"

command -v docker >/dev/null 2>&1 ||
	fail "Docker is not installed. Install it first: https://docs.docker.com/engine/install/"
docker compose version >/dev/null 2>&1 ||
	fail "the Docker Compose plugin is missing ('docker compose'). Install it with Docker: https://docs.docker.com/compose/install/linux/"
docker info >/dev/null 2>&1 ||
	fail "cannot reach the Docker daemon. Start Docker, or run as root / add your user to the docker group."

# An unreadable .env would read as empty and silently replace the token every computer uses.
if [ -f .env ] && [ ! -r .env ]; then
	fail ".env exists but $(id -un) cannot read it. Run install.sh as the user who installed the relay (or with sudo)."
fi

# Read one key from an existing .env. Parsed with sed, never sourced: the file is data, not code.
env_value() {
	[ -f .env ] || return 0
	sed -n "s/^$1=//p" .env | tail -n 1
}

old_domain=$(env_value RELAY_DOMAIN)
old_email=$(env_value ACME_EMAIL)
token=$(env_value RELAY_HOST_TOKEN)
mem_limit=$(env_value RELAY_MEM_LIMIT)
max_message_bytes=$(env_value RELAY_MAX_MESSAGE_BYTES)
rust_log=$(env_value RUST_LOG)

if [ -z "$domain" ]; then
	domain=$old_domain
fi
if [ -z "$domain" ]; then
	[ -t 0 ] || usage_error "give the relay's domain, for example: ./install.sh relay.example.com"
	printf 'Domain of this server (for example relay.example.com): '
	read -r domain || domain=
fi
domain=$(printf '%s' "$domain" | tr '[:upper:]' '[:lower:]')
case $domain in
'' | *[!a-z0-9.-]* | .* | *. | -* | *- | *..*)
	fail "'$domain' is not a domain name. Use only the name, like relay.example.com (no https://, path or port)."
	;;
*.*) ;;
*) fail "'$domain' is not a full domain name, like relay.example.com. An IP address alone does not work." ;;
esac
case $domain in
*[!0-9.]*) ;;
*) fail "'$domain' is an IP address. Use a domain name, like relay.example.com: an IP address alone does not work." ;;
esac

if [ "$email_given" -eq 0 ]; then
	email=$old_email
	if [ -z "$email" ] && [ ! -f .env ] && [ -t 0 ]; then
		printf "Email for Let's Encrypt notices (leave empty to skip): "
		read -r email || email=
	fi
fi
case $email in
'') ;;
*[[:space:]]* | *@*@*) fail "'$email' is not an email address." ;;
?*@?*.?*) ;;
*) fail "'$email' is not an email address." ;;
esac

if [ "$rotate" -eq 1 ] || [ -z "$token" ] || [ "$token" = "$PLACEHOLDER_TOKEN" ]; then
	if command -v openssl >/dev/null 2>&1; then
		token=$(openssl rand -hex 32)
	else
		token=$(od -An -tx1 -N32 /dev/urandom | tr -d ' \n')
	fi
	case $token in
	*[!0-9a-f]*) fail "could not make a random token." ;;
	esac
	[ ${#token} -eq 64 ] || fail "could not make a random token."
fi

# Written with printf (a shell builtin), so the token never appears in a process list.
umask 077
{
	printf '# Written by install.sh. Holds the relay token: keep it private, never commit it.\n'
	printf 'RELAY_DOMAIN=%s\n' "$domain"
	printf 'ACME_EMAIL=%s\n' "$email"
	printf 'RELAY_HOST_TOKEN=%s\n' "$token"
	printf 'RELAY_MEM_LIMIT=%s\n' "${mem_limit:-512m}"
	printf 'RELAY_MAX_MESSAGE_BYTES=%s\n' "$max_message_bytes"
	printf 'RUST_LOG=%s\n' "${rust_log:-info}"
} >.env.tmp
chmod 600 .env.tmp
mv .env.tmp .env

echo "Building and starting the relay. The first run builds both images and can take"
echo "several minutes."
# --pull: an upgrade also picks up fixes in the base images (Caddy serves the Internet).
docker compose build --pull
docker compose up -d

url="https://$domain/controller.html"
page_ok() {
	if command -v curl >/dev/null 2>&1; then
		curl -fsS -o /dev/null --connect-timeout 5 --max-time 10 "$url" 2>/dev/null
	else
		wget -q -O /dev/null -T 10 "$url" 2>/dev/null
	fi
}

if command -v curl >/dev/null 2>&1 || command -v wget >/dev/null 2>&1; then
	echo "Waiting for $url (getting the certificate can take a minute)..."
	# Bounded by time, not tries: a try fails in a moment while DNS or the certificate is not
	# ready yet, and takes up to 10 s when a firewall drops packets.
	deadline=$(($(date +%s) + 300))
	until page_ok; do
		if [ "$(date +%s)" -ge "$deadline" ]; then
			cat >&2 <<EOF
install.sh: $url did not answer after 5 minutes.
Most likely:
  - the domain's DNS record (A, and AAAA if you use IPv6) does not point at this server yet;
  - a firewall blocks ports 80 and 443.
See what Caddy says: docker compose logs caddy
Fix it and run ./install.sh again: your token is kept.
EOF
			exit 1
		fi
		sleep 5
	done
else
	echo "Could not check the page (no curl or wget). Open $url in a browser to check."
fi

# printf, not a here-document: some shells back those with a temporary file.
printf '\nThe relay is running.\n\n'
printf 'Relay URL: wss://%s/ws\n' "$domain"
printf 'Token:     %s\n\n' "$token"
printf 'Keep the token secret. It is saved in %s/.env, readable only by you.\n' "$(pwd)"
echo "In Puppeteer: turn on Settings > Features > Remote control (Beta), open"
echo "Remote control in the Agent group of the sidebar, and enter both values."
if [ "$rotate" -eq 1 ]; then
	echo "This is a new token: enter it again on every computer that uses this relay."
fi
