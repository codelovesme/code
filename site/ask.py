# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""What an AI can ask of a program, each with Code's own answer.

An answer is shorter here than the command gives it. check_ai.py runs every
command and fails when something shown is not in what it says.
"""

import html
import re

import reference

# (name, question, arguments, program, answer, what stands out in each, in words)
QUESTIONS = [
    ("can", "What can it do?", "handlers cell.code", "cell", '''{
  "name": "Divide",
  "fields": [
    { "wire_name": "food", "type": "Number" }
  ],
  "answers": [
    { "name": "Hungry" },
    { "name": "Divided" }
  ]
}''', [], ['"Hungry"', '"Divided"'],
     "Every message it takes, and every answer it gives. Your AI need not read the rest."),
    ("right", "Is this right?", "check cell.code", "wrong", '''{
  "code": "absent-field",
  "location": { "line": 7, "column": 13 },
  "field": "cels",
  "suggestion": "cells"
}''', ["cels"], ['"cells"'],
     "Where it is wrong, and what to write instead. Before it runs."),
    ("happened", "What happened?", "trace cell.code", "cell", '''{
  "particle": {
    "_class": "Divide", "food": 12
  },
  "answer": {
    "_class": "Divided", "cells": 2
  }
}''', [], ['"Divided"'],
     "Every message and its answer, in order. Nothing to print, nothing to guess."),
    ("broke", "Did I break it?", "replay before.json cell.code", "changed", '''{
  "status": "mismatch",
  "expected": {
    "_class": "Divided", "cells": 2
  },
  "actual": { "_class": "Hungry" }
}''', ["20"], ['"mismatch"', '"Hungry"'],
     "The same messages again, after a change. It says which answer is another one now."),
]


def standing_out(drawn: str, words: list) -> str:
    for word in words:
        if drawn.count(word) != 1:
            raise SystemExit(f"ask.py: {word} is there {drawn.count(word)} times")
        drawn = drawn.replace(word, f"<mark>{word}</mark>")
    return drawn


def data(answer: str) -> str:
    return re.sub(r'("\w+")(?=: )', r'<span class="key">\1</span>', html.escape(answer, quote=False))


def figures(program: str, arguments: str, answer: str, here: list, there: list) -> str:
    return (
        f'<figure><figcaption>cell.code</figcaption><pre tabindex="0"><code>{standing_out(reference.coloured(program), here)}</code></pre></figure>'
        f'<figure class="said"><figcaption><span>$</span> code {arguments}</figcaption>'
        f'<pre tabindex="0"><code>{standing_out(data(answer), there)}</code></pre></figure>'
    )


def box(source) -> str:
    """The questions, one at a time: for the home page. `source` reads a program."""
    asked, answered = [], []
    for at, (name, question, arguments, program, answer, here, there, words) in enumerate(QUESTIONS):
        asked.append(f'<label><input type="radio" name="question" value="{name}"{" checked" if at == 0 else ""} />{question}</label>')
        answered.append(f'<div class="{name}">{figures(source(f"ai/{program}.code"), arguments, answer, here, there)}<p>{words}</p></div>')
    return (
        f'<div class="asking"><fieldset><legend class="visually-hidden">What your AI asks</legend>{"".join(asked)}</fieldset>'
        f'<div class="asked">{"".join(answered)}</div></div>'
    )


def rows(source) -> str:
    """The same questions under each other, for the page that is about them."""
    return "".join(
        f'<article class="asked" id="{name}"><h3>{question}</h3><p>{words}</p>'
        f'<div>{figures(source(f"ai/{program}.code"), arguments, answer, here, there)}</div></article>\n'
        for name, question, arguments, program, answer, here, there, words in QUESTIONS
    )


# What to say to an AI that has never seen Code, ready to copy.
GIVE = (
    '<div class="give"><div><strong>It has never seen Code? One page is enough.</strong>'
    '<p id="for-your-ai">Read https://code.codeloves.me/agents.md first: it is the whole Code language on one page. Then write this in Code:</p></div>'
    '<button type="button" class="btn btn-primary" data-copies="for-your-ai">Copy for your AI</button></div>'
)
