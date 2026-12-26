#!/bin/sh
# Makes the git repository of the git examples: the history of a small project,
# a URL shortener. The authors and dates are fixed, so that every run gives the
# same commits.
#
#   ./make-project.sh [DIRECTORY]     (default: project)
set -eu

directory=${1:-project}
if [ -e "$directory" ]; then
    echo "make-project.sh: $directory is there already" >&2
    exit 1
fi

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
git init -q "$directory"
cd "$directory"
git symbolic-ref HEAD refs/heads/main
git config core.autocrlf false

# who NAME EMAIL DATE: the author and committer of what follows.
who() {
    export GIT_AUTHOR_NAME="$1" GIT_AUTHOR_EMAIL="$2" GIT_AUTHOR_DATE="$3"
    export GIT_COMMITTER_NAME="$1" GIT_COMMITTER_EMAIL="$2" GIT_COMMITTER_DATE="$3"
}
maya() { who "Maya Chen" maya@example.com "$1"; }
tom() { who "Tom Okafor" tom@example.com "$1"; }
priya() { who "Priya Nair" priya@example.com "$1"; }

commit() {
    git add -A
    git commit -q -m "$1"
}

maya "2026-09-01T09:00:00+02:00"
cat > README.md <<END
# tinylink

A small URL shortener.
END
cat > server.py <<END
from http.server import BaseHTTPRequestHandler, HTTPServer

LINKS = {}


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        target = LINKS.get(self.path[1:])
        self.send_response(302 if target else 404)
        if target:
            self.send_header("Location", target)
        self.end_headers()


HTTPServer(("", 8080), Handler).serve_forever()
END
commit "Serve redirects from memory"

maya "2026-09-02T17:30:00+02:00"
cat > store.py <<END
import json
from pathlib import Path

PATH = Path("links.json")


def load():
    return json.loads(PATH.read_text()) if PATH.exists() else {}


def save(links):
    PATH.write_text(json.dumps(links))
END
sed -i.bak 's/^LINKS = {}$/LINKS = load()/; 1a\
from store import load' server.py
rm server.py.bak
commit "Keep links in a file"

tom "2026-09-04T11:12:00+01:00"
cat > shorten.py <<END
import hashlib


def slug(url):
    return hashlib.sha256(url.encode()).hexdigest()[:7]
END
commit "Make slugs from a hash of the URL"

tom "2026-09-05T16:05:00+01:00"
mkdir tests
cat > tests/test_shorten.py <<END
from shorten import slug


def test_slug_is_short():
    assert len(slug("https://example.com/")) == 7
END
commit "Test the slugs"
GIT_COMMITTER_DATE="$GIT_COMMITTER_DATE" git tag -a v0.1.0 -m "First release"

git branch metrics

priya "2026-09-09T10:00:00+05:30"
mkdir tinylink
git mv server.py tinylink/server.py
git mv store.py tinylink/store.py
git mv shorten.py tinylink/shorten.py
commit "Move the code into a package"

git checkout -q metrics
tom "2026-09-10T09:40:00+01:00"
cat > metrics.py <<END
from collections import Counter

HITS = Counter()


def hit(slug):
    HITS[slug] += 1


def top(n=10):
    return HITS.most_common(n)
END
commit "Count the hits of each link"

tom "2026-09-11T14:20:00+01:00"
cat > tests/test_metrics.py <<END
from metrics import hit, top


def test_top_counts_hits():
    hit("a")
    hit("a")
    hit("b")
    assert top(1) == [("a", 2)]
END
commit "Test the hit counts"

git checkout -q main
priya "2026-09-12T12:00:00+05:30"
GIT_MERGE_AUTOEDIT=no git merge -q --no-ff metrics -m "Merge the hit counts"
git branch -q -d metrics
git mv metrics.py tinylink/metrics.py
commit "Move the metrics into the package"

maya "2026-09-16T15:45:00+02:00"
cat >> tinylink/store.py <<END


def add(url, slug):
    links = load()
    links[slug] = url
    save(links)
END
cat >> README.md <<END

Run it with \`python -m tinylink.server\`, then open http://localhost:8080/SLUG.
END
commit "Add links with a function"
git tag -a v0.2.0 -m "Hit counts and a package"

priya "2026-09-23T09:15:00+05:30"
cat > tinylink/limits.py <<END
import time

PER_MINUTE = 60
seen = {}


def allow(client):
    now = time.time()
    recent = [t for t in seen.get(client, []) if now - t < 60]
    seen[client] = recent + [now]
    return len(recent) < PER_MINUTE
END
commit "Limit how often a client may ask"

tom "2026-09-25T18:02:00+01:00"
sed -i.bak 's/PER_MINUTE = 60/PER_MINUTE = 120/' tinylink/limits.py
rm tinylink/limits.py.bak
commit "Allow 120 requests a minute"
git tag -a v1.0.0 -m "Ready for everyone"

maya "2026-10-02T11:30:00+02:00"
sed -i.bak 's/\[:7\]/[:8]/' tinylink/shorten.py
sed -i.bak 's/== 7/== 8/' tests/test_shorten.py
rm tinylink/shorten.py.bak tests/test_shorten.py.bak
commit "Fix a slug collision: eight characters"
git tag v1.0.1
