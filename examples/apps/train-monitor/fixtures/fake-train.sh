#!/bin/sh
# Prints what a training loop prints: a step and a falling loss, five
# times a second. Run it in the train-monitor window's shell.
#   sh fake-train.sh [STEPS]
steps=${1:-300}
i=0
while [ "$i" -lt "$steps" ]; do
  awk -v i="$i" 'BEGIN { printf "step %d loss %.4f\n", i, 2.2 * exp(-i / 90) + 0.25 + 0.04 * sin(i * 0.4) }'
  i=$((i + 1))
  sleep 0.2
done
