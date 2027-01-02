#!/usr/bin/env python3
# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""gen.py SEED -> a random, mostly well-typed Code program (differential fuzzing).

Variables keep a kind: n* numbers, l* lists of numbers, o* objects with
number fields a/b/c, s* strings, m* mixed lists, b* booleans. Reads and writes
mostly respect the kind, so programs run deep; a small share do not, to test
failures alike in both modes."""
import random, sys

r = random.Random(int(sys.argv[1]))
CHAOS = 0.0
NUMS = ["n0", "n1", "n2"]
LISTS = ["l0", "l1"]
OBJS = ["o0", "o1"]
STRS = ["s0", "s1"]
MIXED = ["m0"]
BOOLS = ["b0"]
PTS = ["p0"]
GRID = ["g0"]
ALL = NUMS + LISTS + OBJS + STRS + MIXED + BOOLS + PTS + GRID


def num_lit():
    return r.choice(["0", "1", "2", "3", "-1", "7", "0.5", "2.25", "10", "100", "1000000", "0.1", "-0"])


def any_lit(d=0):
    k = r.random()
    if k < 0.3 or d >= 2:
        return num_lit()
    if k < 0.45:
        return r.choice(['"a"', '"bc"', '""', '"x y"', '"é"', '"\\$"'])
    if k < 0.55:
        return r.choice(["true", "false", "null"])
    if k < 0.8:
        return "[" + ", ".join(any_lit(d + 1) for _ in range(r.randint(0, 4))) + "]"
    fields = r.sample(["a", "b", "c", "d"], r.randint(0, 3))
    return "{" + ", ".join(f"{f} = {any_lit(d + 1)}" for f in fields) + "}" if fields else "{}"


def idx(scope):
    opts = ["0", "1", "2", "3", "length - 1"] + ([num_lit()] if r.random() < 0.1 else [])
    if "i" in scope:
        opts += ["i", "i", "(i + 1)", "(i * 2)", "(i - 1)"]
    if "k" in scope:
        opts += ["k"]
    return r.choice(opts)


def num(d, scope):
    if r.random() < CHAOS:
        return r.choice(ALL)
    k = r.random()
    pool = NUMS + [s for s in scope if s in ("i", "x", "k")]
    if d >= 3 or k < 0.3:
        return num_lit() if r.random() < 0.4 else r.choice(pool)
    if k < 0.6:
        op = r.choice(["+", "-", "*", "/", "+", "*"])
        rhs = num(d + 1, scope)
        if op == "/" and r.random() < 0.8:
            rhs = r.choice(["2", "4", "0.5", "3"])
        return f"({num(d + 1, scope)} {op} {rhs})"
    if k < 0.8:
        return f"{r.choice(LISTS)}[{idx(scope)}]"
    if k < 0.85:
        return f"{r.choice(OBJS)}.{r.choice('abc')}"
    if k < 0.9:
        return f"p0[{idx(scope)}].{r.choice('xy')}"
    if k < 0.95:
        return f"g0[{idx(scope)}][{idx(scope)}]"
    return f"(-{num(d + 1, scope)})"


def boolean(scope):
    k = r.random()
    if k < 0.6:
        return f"{num(1, scope)} {r.choice(['=', '≠', '<', '>', '≤', '≥'])} {num(1, scope)}"
    if k < 0.7:
        return r.choice(BOOLS)
    if k < 0.8:
        return f"{r.choice(LISTS)} = {r.choice(LISTS)}"
    if k < 0.9:
        return f"{r.choice(LISTS + OBJS + MIXED)}[{idx(scope)}] = null"
    return f"not ({boolean(scope)})"


def failing(pad, scope):
    """An emit that may fail: asked about, or let go up to whoever takes it."""
    sent = f"{{ v = {num(1, scope)}, w = {r.choice(LISTS)} }}"
    got = f"got{r.randint(0, 9**6)}"
    c = r.random()
    if c < 0.45:
        return [f"{pad}send Kept {sent} to this get {got}", f"{pad}{r.choice(STRS)} += {got}.said"]
    lines = [f"{pad}send Via {sent} to this get {got}"]
    if c < 0.9:
        lines.append(f"{pad}if {got} ∈ Exception, {r.choice(STRS)} += \"${got}.message ${got}.at ${got}.handler\"")
    return lines + [f"{pad}if {got} ∈ Answer, {r.choice(NUMS)} = {got}.value"]


def stmt(ind, d, scope):
    pad = "    " * ind
    if r.random() < 0.05:
        return failing(pad, scope)
    k = r.random()
    if k < 0.18:
        return [f"{pad}{r.choice(NUMS)} = {num(0, scope)}"]
    if k < 0.26:
        return [f"{pad}{r.choice(LISTS)} += {num(1, scope)}"]
    if k < 0.36:
        return [f"{pad}{r.choice(LISTS)}[{idx(scope)}] = {num(1, scope)}"]
    if k < 0.42:
        return [f"{pad}{r.choice(OBJS)}.{r.choice('abc')} = {num(1, scope)}"]
    if k < 0.46:
        return [f"{pad}{r.choice(STRS)} += {r.choice(NUMS + ['\"z\"'])}"]
    if k < 0.47 or r.random() < 0.08:
        a = r.choice(STRS)
        c = r.random()
        if c < 0.3:
            return [f'{pad}{a} = "<$n0|$s1|$l0|$o0.a|$p0>" + {a}[0, 3)']
        if c < 0.5:
            return [f"{pad}{a} = {r.choice(STRS)}({r.choice(['0', '1', '2'])}, length]"]
        if c < 0.7:
            return [f"{pad}{a} = {a}[{r.choice(['0', '1'])}, {r.choice(['length', 'length - 1', '4'])})"]
        if c < 0.85:
            return [f"{pad}{a} += {r.choice(['"é"', '"ğü"', '"\\n"', '"a\\tb"', '"日本"', '"\\\\"'])}"]
        return [f"{pad}if {a} = {r.choice(STRS)}, {r.choice(NUMS)} = {r.choice(NUMS)} + 1"]
    if k < 0.5:
        return [f"{pad}{r.choice(MIXED)} += {r.choice(NUMS + STRS + LISTS + ['null'])}"]
    if k < 0.53:
        a, b = r.sample(LISTS, 2)
        return [f"{pad}{a} = {b}"]
    if k < 0.56:
        l = r.choice(LISTS)
        return [f"{pad}if {l} ≠ [], {l} = {l}[0, length - 1)", f"{pad}{l} += {num(1, scope)}"]
    if k < 0.58:
        return [f"{pad}{r.choice(OBJS)} = {r.choice(OBJS)} + {{ {r.choice('abc')} = {num(1, scope)} }}"]
    if k < 0.6:
        return [f"{pad}{r.choice(BOOLS)} = {boolean(scope)}"]
    if k < 0.62:
        return [f"{pad}p0[{idx(scope)}].{r.choice('xy')} = {num(1, scope)}"]
    if k < 0.635:
        return [f"{pad}p0 += {{ x = {num(1, scope)}, y = {num(1, scope)} }}"]
    if k < 0.65:
        return [f"{pad}g0[{idx(scope)}][{idx(scope)}] = {num(1, scope)}"]
    if k < 0.66:
        return [f"{pad}g0 += [[{num(1, scope)}, {num(1, scope)}, {num(1, scope)}, {num(1, scope)}]]"]
    if k < 0.67:
        l = r.choice(LISTS)
        return [f"{pad}if {l} ≠ []", f"{pad}    {r.choice(NUMS)} = {l}[length - 1]", f"{pad}    {l} = {l}[0, length - 1)"]
    if k < 0.672:
        c = r.random()
        n = r.choice(NUMS)
        if c < 0.3:
            return [f"{pad}loop key, val over {r.choice(OBJS)}", f"{pad}    {n} = {n} + val", f'{pad}    if key = "b", {n} = {n} * 2']
        if c < 0.5:
            return [f"{pad}{r.choice(OBJS)} = {r.choice(OBJS)} + {r.choice(OBJS)}"]
        if c < 0.7:
            return [f"{pad}if {r.choice(ALL)} ∈ {r.choice(['Number', 'String', 'Array', 'Object', 'Boolean', 'Null'])}, {n} = {n} + 3"]
        if c < 0.85:
            return [f"{pad}if {r.choice(OBJS)} = {r.choice(OBJS)}, {n} = {n} - 1"]
        return [f"{pad}if m0[{idx(scope)}] ∈ String, s0 += m0[{idx(scope)}]"]
    if k < 0.675:
        return [f"{pad}send Risky {{ v = {num(1, scope)}, w = {r.choice(LISTS)} }} to this get risk",
                f"{pad}if risk ∈ Exception, {r.choice(STRS)} += risk.message",
                f"{pad}if risk ∈ Answer, {r.choice(NUMS)} = risk.value"]
    if k < 0.68:
        return [f"{pad}send Calc {{ v = {num(1, scope)}, w = {r.choice(LISTS)} }} to this get got", f"{pad}if got ∈ Answer, {r.choice(NUMS)} = got.value"]
    if k < 0.7 and d < 2:
        out = [f"{pad}if {boolean(scope)}"]
        for _ in range(r.randint(1, 3)):
            out += stmt(ind + 1, d + 1, scope)
        return out
    if k < 0.85 and d < 2 and "i" not in scope:
        bound = r.choice(["3", "5", "8"])
        out = [f"{pad}i = 0", f"{pad}loop", f"{pad}    if i ≥ {bound}, break"]
        for _ in range(r.randint(1, 4)):
            out += stmt(ind + 1, d + 1, scope + ("i",))
        if r.random() < 0.2:
            out.append(f"{pad}    if i = 2, continue" if False else f"{pad}    if i = 7, break")
        out.append(f"{pad}    i = i + 1")
        return out
    if k < 0.95 and d < 2 and "x" not in scope:
        two = r.random() < 0.3
        head = f"loop k, x over {r.choice(LISTS)}" if two else f"loop x over {r.choice(LISTS)}"
        out = [pad + head]
        for _ in range(r.randint(1, 3)):
            out += stmt(ind + 1, d + 1, scope + (("x", "k") if two else ("x",)))
        return out
    if k < 0.97:
        return [f"{pad}{r.choice(MIXED)} = {r.choice(['[]', '[1, "u"]', '[null, 2.5]'])}"]
    return [f"{pad}assert {boolean(scope)} or true"]


lines = ['link "console.so" as term']
for v in NUMS:
    lines.append(f"{v} = {num_lit()}")
for v in LISTS:
    lines.append(f"{v} = [" + ", ".join(num_lit() for _ in range(r.randint(8, 12))) + "]")
for v in OBJS:
    lines.append(f"{v} = {{ a = {num_lit()}, b = {num_lit()}, c = {num_lit()} }}")
lines += ['s0 = "s"', 's1 = "çay ☕ ok"', "m0 = [1, \"t\", null]", "b0 = true"]
lines.append("p0 = [" + ", ".join(f"{{ x = {num_lit()}, y = {num_lit()} }}" for _ in range(r.randint(8, 10))) + "]")
lines.append("g0 = [" + ", ".join("[" + ", ".join(num_lit() for _ in range(8)) + "]" for _ in range(8)) + "]")
# A program that takes what fails at its top, as often as not.
if r.random() < 0.7:
    lines += [
        "Exception { message ∈ String, at ∈ String ∪ Null, handler ∈ String ∪ Null, … } =>",
        '    send Print { value = "failed: $message $at $handler" } to term',
    ]
    # What everything came to by then: the top level goes no further.
    lines += [f'    send Print {{ value = "${v}" }} to term' for v in ALL]
    if r.random() < 0.2:
        lines.append("    x = 1 / (n0 - n0)")
    lines.append("    return Done")
lines += [
    "Calc { v ∈ Number, w ∈ Array } =>",
    "    t = v",
    "    loop q over w",
    "        if q > t, t = t + q",
    "    if t > 1000, return Big {}",
    "    return Answer { value = t * 2 }",
    "Risky { v ∈ Number, w ∈ Array } =>",
    "    u = w[3] / (v - 1)",
    "    w[0] = u",
    "    assert u < 100",
    "    return Answer { value = u + w[length - 1] }",
    # Nothing asks here: it goes up, out of a loop and with values in hand.
    "Via { v ∈ Number, w ∈ Array } =>",
    '    seen = ["$v"]',
    "    loop q over w",
    '        seen += "$q"',
    "        if q > v, continue",
    "        send Risky { v = q, w = w } to this get risk",
    "        if risk.value > 50, return Exception { message = \"over $seen\", past = risk }",
    "    return Answer { value = v }",
    "Kept { v ∈ Number, w ∈ Array } =>",
    '    held = ["$v"]',
    "    send Via { v = v, w = w } to this get via",
    '    held += "$via.value"',
    '    after = "after"',
    '    return Kept { said = "$held" }',
    "    Exception { message ∈ String, at ∈ String ∪ Null, handler ∈ String ∪ Null, past ∈ Any, … } =>",
    f"        half = {r.choice(['v / 2', 'v / w[2]', 'w[99] + 1'])}",
    '        return Kept { said = "$message $at $handler $past $held $after $half" }',
    "Tagged { _class ∈ String, v ∈ Any } =>",
    '    return Answer { value = "$_class $v" }',
]
for _ in range(r.randint(5, 14)):
    lines += stmt(0, 0, ())
for v in ALL:
    lines.append(f"q_{v} = [{v}]")  # one line even for a text with a newline
    lines.append(f'p_{v} = "$q_' + v + '"')
    lines.append(f"send Print {{ value = p_{v} }} to term")
# The class through a field list: the emit written out, and a particle built first.
lines += [
    "send Tagged { v = n0 } to this get t0",
    "tagged = Tagged { v = n1 }",
    "send tagged to this get t1",
    'p_t = "$t0.value $t1.value"',
    "send Print { value = p_t } to term",
]
# What a value is taken as, where it is and where it is not.
for v in r.sample(MIXED + OBJS + LISTS, 3):
    label = r.choice(["Any", "Array", "Array of Number", "{ a ∈ Number, … }", "Object", "Array of Number ∪ Object"])
    lines += [
        f"Taken{v} {{ v ∈ Any }} =>",
        f"    return Answer {{ value = v as {label} }}",
        f"send Taken{v} {{ v = {v} }} to this get taken_{v}",
        f"if taken_{v} ∈ Exception, send Print {{ value = taken_{v}.message }} to term",
    ]
if r.random() < 0.3:
    lines += [f"send Exit {{ code = {r.choice(['0', '3', 'n0', '-1'])} }} to core get stays", 'send Print { value = "$stays" } to term']
print("\n".join(lines))
