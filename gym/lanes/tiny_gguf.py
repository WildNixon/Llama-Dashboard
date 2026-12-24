"""A small random Llama model as a GGUF file, and this lane's own forward pass over it, in plain Python.

The lab's pictures are checked against these numbers: attention, its entropy and the logit lens are worked out here
from the weights, with ggml's conventions for a `llama` model (rotary pairs 2i and 2i+1, RMS norm, SiLU gate)."""
import json
import math
import random
import struct

HP = {"vocab": 64, "embd": 32, "heads": 4, "kv": 2, "layers": 3, "ff": 48, "ctx": 128, "eps": 1e-5, "base": 10000.0}
TOKENS = ["<unk>", "<s>", "</s>", "<0x0A>"] + ["\u2581tok%d" % i for i in range(4, HP["vocab"])]


def weights(seed=7):
    r, h = random.Random(seed), HP
    d = h["embd"] // h["heads"]
    mat = lambda rows, cols, s: [[r.gauss(0, s) for _ in range(cols)] for _ in range(rows)]  # noqa: E731
    w = {"token_embd.weight": mat(h["vocab"], h["embd"], 1.0), "output_norm.weight": [1 + 0.1 * r.random() for _ in range(h["embd"])], "output.weight": mat(h["vocab"], h["embd"], 0.35)}
    for n in range(h["layers"]):
        b = "blk.%d." % n
        w[b + "attn_norm.weight"] = [1 + 0.1 * r.random() for _ in range(h["embd"])]
        w[b + "ffn_norm.weight"] = [1 + 0.1 * r.random() for _ in range(h["embd"])]
        w[b + "attn_q.weight"] = mat(h["heads"] * d, h["embd"], 0.3)
        w[b + "attn_k.weight"] = mat(h["kv"] * d, h["embd"], 0.3)
        w[b + "attn_v.weight"] = mat(h["kv"] * d, h["embd"], 0.3)
        w[b + "attn_output.weight"] = mat(h["embd"], h["heads"] * d, 0.3)
        w[b + "ffn_gate.weight"] = mat(h["ff"], h["embd"], 0.2)
        w[b + "ffn_up.weight"] = mat(h["ff"], h["embd"], 0.2)
        w[b + "ffn_down.weight"] = mat(h["embd"], h["ff"], 0.2)
    f32 = lambda x: struct.unpack("<f", struct.pack("<f", x))[0]  # noqa: E731 - what the file holds
    return {k: [f32(x) for x in v] if isinstance(v[0], float) else [[f32(x) for x in row] for row in v] for k, v in w.items()}


def write(path, w):
    h, s = HP, lambda t: struct.pack("<Q", len(t.encode())) + t.encode()
    u32, f32, st = (lambda v: struct.pack("<II", 4, v)), (lambda v: struct.pack("<If", 6, v)), (lambda v: struct.pack("<I", 8) + s(v))
    arr = lambda t, items: struct.pack("<IIQ", 9, t, len(items)) + b"".join(items)  # noqa: E731
    kv = [("general.architecture", st("llama")), ("general.name", st("tiny random")), ("general.file_type", u32(0)), ("general.alignment", u32(32)), ("llama.context_length", u32(h["ctx"])), ("llama.embedding_length", u32(h["embd"])),
          ("llama.block_count", u32(h["layers"])), ("llama.feed_forward_length", u32(h["ff"])), ("llama.attention.head_count", u32(h["heads"])), ("llama.attention.head_count_kv", u32(h["kv"])),
          ("llama.attention.layer_norm_rms_epsilon", f32(h["eps"])), ("llama.rope.freq_base", f32(h["base"])), ("llama.rope.dimension_count", u32(h["embd"] // h["heads"])), ("llama.vocab_size", u32(h["vocab"])),
          ("tokenizer.ggml.model", st("llama")), ("tokenizer.ggml.tokens", arr(8, [s(t) for t in TOKENS])), ("tokenizer.ggml.scores", arr(6, [struct.pack("<f", -float(i)) for i in range(h["vocab"])])),
          ("tokenizer.ggml.token_type", arr(5, [struct.pack("<i", 2 if i == 0 else 3 if i < 3 else 6 if i == 3 else 1) for i in range(h["vocab"])])),
          ("tokenizer.ggml.bos_token_id", u32(1)), ("tokenizer.ggml.eos_token_id", u32(2)), ("tokenizer.ggml.unknown_token_id", u32(0))]
    infos, data = b"", b""
    for name, v in w.items():
        dims = [len(v)] if isinstance(v[0], float) else [len(v[0]), len(v)]
        flat = v if isinstance(v[0], float) else [x for row in v for x in row]
        infos += s(name) + struct.pack("<I", len(dims)) + b"".join(struct.pack("<Q", d) for d in dims) + struct.pack("<IQ", 0, len(data))
        data += struct.pack("<%df" % len(flat), *flat)
        data += b"\0" * (-len(data) % 32)
    head = b"GGUF" + struct.pack("<IQQ", 3, len(w), len(kv)) + b"".join(s(k) + v for k, v in kv) + infos
    with open(path, "wb") as fh:
        fh.write(head + b"\0" * (-len(head) % 32) + data)


def softmax(v):
    top = max(v)
    e = [math.exp(x - top) for x in v]
    z = sum(e)
    return [x / z for x in e]


def mul(m, x):
    return [sum(a * b for a, b in zip(row, x)) for row in m]


def norm(x, g):
    k = 1 / math.sqrt(sum(a * a for a in x) / len(x) + HP["eps"])
    return [a * k * b for a, b in zip(x, g)]


def rope(v, pos):
    out = list(v)
    for i in range(0, len(v), 2):
        t = pos * HP["base"] ** (-i / len(v))
        c, s = math.cos(t), math.sin(t)
        out[i], out[i + 1] = v[i] * c - v[i + 1] * s, v[i] * s + v[i + 1] * c
    return out


def forward(w, tokens):
    """attention[layer][head][to][from], lens[layer][to] = probabilities over the vocabulary."""
    h, d = HP, HP["embd"] // HP["heads"]
    xs, att, lens = [list(w["token_embd.weight"][t]) for t in tokens], [], []
    for n in range(h["layers"]):
        b = "blk.%d." % n
        ys = [norm(x, w[b + "attn_norm.weight"]) for x in xs]
        q, k, v = ([mul(w[b + "attn_%s.weight" % c], y) for y in ys] for c in "qkv")
        part = lambda row, i: row[i * d:(i + 1) * d]  # noqa: E731
        layer, outs = [], [[] for _ in tokens]
        for a in range(h["heads"]):
            g = a * h["kv"] // h["heads"]
            qs, ks, vs = [rope(part(r, a), p) for p, r in enumerate(q)], [rope(part(r, g), p) for p, r in enumerate(k)], [part(r, g) for r in v]
            head = []
            for to in range(len(tokens)):
                p = softmax([sum(x * y for x, y in zip(qs[to], ks[f])) / math.sqrt(d) for f in range(to + 1)])
                head.append(p + [0.0] * (len(tokens) - to - 1))
                outs[to] += [sum(p[f] * vs[f][i] for f in range(to + 1)) for i in range(d)]
            layer.append(head)
        att.append(layer)
        xs = [[a + b_ for a, b_ in zip(x, mul(w[b + "attn_output.weight"], o))] for x, o in zip(xs, outs)]
        for i, x in enumerate(xs):
            y = norm(x, w[b + "ffn_norm.weight"])
            gate, up = mul(w[b + "ffn_gate.weight"], y), mul(w[b + "ffn_up.weight"], y)
            xs[i] = [a + c for a, c in zip(x, mul(w[b + "ffn_down.weight"], [g / (1 + math.exp(-g)) * u for g, u in zip(gate, up)]))]
        lens.append([softmax(mul(w["output.weight"], norm(x, w["output_norm.weight"]))) for x in xs])
    return att, lens


def top(p, n):
    return [[i, math.log(p[i])] for i in sorted(range(len(p)), key=lambda i: -p[i])[:n]]


def entropy_bits(p):
    return -sum(x * math.log2(x) for x in p if x > 0)


def reference(path, pairs):
    with open(path, "w") as fh:
        json.dump({"top": pairs}, fh)
