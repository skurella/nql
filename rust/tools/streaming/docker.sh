# Sourced by the streaming scripts: start the Docker daemon if it is not running.
ensure_docker() {
  docker info >/dev/null 2>&1 && return
  nohup dockerd >/tmp/dockerd.log 2>&1 &
  for _ in $(seq 1 300); do
    docker info >/dev/null 2>&1 && return
    sleep 0.1
  done
  echo "dockerd did not start; see /tmp/dockerd.log" >&2
  return 1
}
