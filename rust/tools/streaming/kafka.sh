#!/usr/bin/env bash
# A single-node Apache Kafka (KRaft) on localhost:9092, in Docker.
#   kafka.sh start | stop
#   kafka.sh topic NAME PARTITIONS
#   kafka.sh produce NAME        # stdin lines; "key<TAB>value", or a value alone (null key)
# `stop` removes the container and with it every topic and record.
set -euo pipefail
. "$(dirname "$(readlink -f "$0")")/docker.sh"

name=nql-kafka
broker_image=apache/kafka-native:latest # starts in about a second; has no CLI tools
cli_image=apache/kafka:latest
broker=localhost:9092

running() { [ "$(docker inspect -f '{{.State.Running}}' $name 2>/dev/null)" = true ]; }
cli() {
  local tool=$1
  shift
  docker run --rm -i --network host "$cli_image" "/opt/kafka/bin/$tool" --bootstrap-server $broker "$@"
}

ensure_docker
case "${1:-}" in
  start)
    running && exit 0
    docker rm -f $name >/dev/null 2>&1 || true
    docker run -d --name $name -p 127.0.0.1:9092:9092 "$broker_image" >/dev/null
    for _ in $(seq 1 300); do
      docker logs $name 2>&1 | grep -q 'Kafka Server started' && exit 0
      running || break
      sleep 0.1
    done
    docker logs $name 2>&1 | tail -20 >&2
    exit 1
    ;;
  stop)
    docker rm -f $name >/dev/null 2>&1 || true
    ;;
  topic)
    cli kafka-topics.sh --create --topic "$2" --partitions "$3" --replication-factor 1
    ;;
  produce)
    cli kafka-console-producer.sh --topic "$2" --command-property acks=all \
      --reader-property parse.key=true --reader-property $'key.separator=\t' \
      --reader-property ignore.error=true
    ;;
  *)
    echo "usage: $0 start|stop|topic NAME PARTITIONS|produce NAME" >&2
    exit 2
    ;;
esac
