#!/usr/bin/env python
# Generate a big Lorry job that mirrors a repository many times. Don't use this
# against a public repository but with Lorry's built-in git-server.
import yaml
import argparse

if __name__ == "__main__":

    parser = argparse.ArgumentParser("gen-lorry")
    parser.add_argument("--url", required=True)
    parser.add_argument("--prefix", default="lorry-")
    parser.add_argument("--n-mirrors", default=200, help="number of mirrors", type=int)

    args = parser.parse_args()

    d = dict()
    
    for i in range(0, args.n_mirrors):
        d[args.prefix + str(i)] = {"type": "git", "url":  args.url}
    
    print(yaml.dump(d))
