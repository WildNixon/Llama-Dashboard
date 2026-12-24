"""A Python stand-in for dash-lab, for G8's selftest only. It knows the lane's own tiny model, so it reads no GGUF."""
import json
import os
import sys

import tiny_gguf as T
from standin_fake import BUGS


def main(argv):
    a = lambda n: argv[argv.index(n) + 1]  # noqa: E731
    toks = [int(x) for x in a("--tokens").split(",")]
    att, lens = T.forward(T.weights(), toks)
    with open(a("--reference")) as fh:
        ref = json.load(fh)["top"]
    mine = T.top(lens[-1][-1], len(ref))
    ok = all(x[0] == y[0] and abs(x[1] - y[1]) <= 0.05 for x, y in zip(mine, ref))
    if not ok:
        print("the predictions differ from llama.cpp's: nothing is drawn")
        if "lab_draws_anyway" not in BUGS:
            sys.exit(1)
    if argv[1] == "run":
        out = a("--out")
        os.makedirs(out, exist_ok=True)
        if "lab_transposed" in BUGS:
            att = [[[list(c) for c in zip(*h)] for h in ly] for ly in att]
        doc = {"layers": len(att), "heads": len(att[0]), "tokens": toks, "attention": att, "entropy_bits": [[[T.entropy_bits(r) for r in h] for h in ly] for ly in att],
               "lens": [[[{"token": t, "text": T.TOKENS[t], "p": p[t]} for t, _ in T.top(p, 5)] for p in ly] for ly in lens]}
        with open(os.path.join(out, "lab.json"), "w") as fh:
            json.dump(doc, fh)
        with open(os.path.join(out, "lab.html"), "w") as fh:
            fh.write("<!DOCTYPE html><title>lab</title><h1>Attention</h1>")
