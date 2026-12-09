#!/bin/sh
# What an assembly is made of. In: {"traveler": ...}. Out: a list of kind and key.
# A real one reads the journey's file on main, e.g. git show main:journeys/$FACTORY_KEY.yml.
case "$FACTORY_KEY" in
  j) echo '[{"kind": "story", "key": "s1"}]' ;;
  *) echo '[]' ;;
esac
