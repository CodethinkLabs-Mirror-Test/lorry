#!/usr/bin/env sh
# A script to walk the workdir file tree and clean up unused files
set -e

for mirror in $(ls "$1"); do
    printf "Processing: %s\n" "$mirror"
    for item in $(ls "$1/$mirror"); do
        printf "  found %s\n" "$item"
        if [ $item != "git-repository" ] && [ $item != "raw-files" ]; then
            read -p "Press y and enter to delete this item " y
            case $y in
                [y]* ) rm -r "$1/$mirror/$item"
            esac
        fi
    done
done
