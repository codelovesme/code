# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""One ordered lesson plan; only ready content becomes a route or a link."""
import html
import json
import re
from pathlib import PurePosixPath


def load_plan(site_dir):
    plan = json.loads((site_dir / 'lessons.json').read_text())
    routes = set()
    for lesson in plan:
        route = PurePosixPath(lesson['route'])
        if route.is_absolute() or '..' in route.parts or route.parent != PurePosixPath('learn') or route.suffix != '.html':
            raise ValueError(f'Invalid lesson route: {route}')
        if str(route) in routes:
            raise ValueError(f'Duplicate lesson route: {route}')
        routes.add(str(route))
        if lesson['ready'] and not (site_dir / lesson['source']).is_file():
            raise ValueError(f'Ready lesson has no content: {lesson["id"]}')
        if 'picture' in lesson and not (site_dir / f'learn/pictures/{lesson["id"]}.svg').is_file():
            raise ValueError(f'Lesson has no picture: {lesson["id"]}')
    return plan


def label(index, plan):
    return 'Quick start' if index == 0 else f'Lesson {index} of {len(plan) - 1}'


def outline(plan, current):
    items = []
    for index, lesson in enumerate(plan):
        title = html.escape(lesson['title'])
        current_attr = ' aria-current="step"' if lesson['id'] == current else ''
        heading = (f'<a href="__ROOT__{lesson["route"]}"{current_attr}>{title}</a>' if lesson['ready']
                   else f'<span{current_attr}>{title}</span>')
        state = 'Ready' if lesson['ready'] else 'Coming soon'
        items.append(f'<li id="path-{lesson["id"]}"><span class="lesson-number">{index if index else "Start"}</span>'
                     f'<div><h3>{heading}</h3><p>{html.escape(lesson["goal"])}</p>'
                     f'<p class="lesson-outcome">{html.escape(lesson["outcome"])}</p></div>'
                     f'<span class="lesson-state">{state}</span></li>')
    return '<ol class="learning-path">' + ''.join(items) + '</ol>'


def road(plan):
    """The lessons as the Learn page has them: a numbered road, with what each one leaves you with."""
    items = []
    for index, lesson in enumerate(plan[1:], 1):
        title = html.escape(lesson['title'])
        where = 'On your machine' if 'project' in lesson else 'In the browser' if 'steps' in lesson else 'Browser and machine'
        picture = (f'<img src="learn/pictures/{lesson["id"]}.svg" width="400" height="200" loading="lazy" alt="{html.escape(lesson["picture"])}" />'
                   if 'picture' in lesson else '')
        heading = f'<a href="{lesson["route"]}">{title}</a>' if lesson['ready'] else f'<span>{title}</span>'
        state = where if lesson['ready'] else 'Coming soon'
        items.append(f'<li id="path-{lesson["id"]}"><span class="lesson-number">{index}</span>{picture}'
                     f'<div><h3>{heading}</h3><p>{html.escape(lesson["outcome"])}</p>'
                     f'<span class="lesson-state">{state}</span></div></li>')
    return '<ol class="learning-path lesson-road">' + ''.join(items) + '</ol>'


def project_files(lesson):
    """The files and commands a lesson's local project is made of."""
    for step in lesson.get('project', {}).get('steps', []):
        yield from step.get('files', {}).values()
        yield step['run']


def file_text(text):
    """A file as a page shows it: without the licence line, which is for the file."""
    return re.sub(r'\A(?:#|\|) Code, https://\S+ Copyright .*\n', '', text).strip()


def figure(code_id, caption, text, kind, copy):
    return (f'<figure class="module-panel lesson-example"><figcaption>{html.escape(caption)}</figcaption>'
            f'<pre class="codeblock" id="{code_id}" tabindex="0">{html.escape(file_text(text))}</pre>'
            f'<button class="tool-btn" data-copy="{code_id}" data-copy-type="{kind}" hidden>{copy}</button>'
            '<p role="status"></p></figure>')


def project_panel(lesson, step, assets):
    """One step in the reader's own project: the files to save, or the change
    to make, the commands, and what they print. `tests/lessons.rs` does the
    same with the same files."""
    name = f'{lesson["id"]}-{step["id"]}'
    parts = [figure(f'{name}-file-{number}', path, assets[source], 'file', f'Copy {html.escape(path)}')
             for number, (path, source) in enumerate(step.get('files', {}).items())]
    if 'edit' in step:
        edit = step['edit']
        parts.append(f'<p>In <code>{html.escape(edit["file"])}</code>, change <code>{html.escape(edit["find"])}</code> '
                     f'to <code>{html.escape(edit["replace"])}</code>:</p>')
    parts.append(figure(f'{name}-run', step.get('title', 'Run it'), assets[step['run']], 'shell', 'Copy commands'))
    if 'output' in step:
        parts.append(f'<div class="lesson-result"><span>It prints</span><pre>{html.escape(step["output"])}</pre></div>')
    return ''.join(parts)


def lesson_assets(site_dir, greeting, plan):
    paths = {path for lesson in plan if lesson['ready']
             for path in [*lesson.get('snippets', {}).values(), *project_files(lesson)]}
    assets = {path: (site_dir / 'lesson-examples' / path).read_text().replace('__HOME_CODE__', greeting.strip())
              for path in paths}
    for lesson in plan:
        if lesson['ready']:
            for path, example in lesson.get('downloads', {}).items():
                assets[path] = (site_dir / 'examples' / f'{example}.code').read_text()
    if not any(lesson['id'] == 'first-program' and lesson['ready'] for lesson in plan):
        return assets
    assets['first-program/start.sh'] = '#!/bin/sh\nset -eu\n# What a new terminal has after the installation.\nPATH="$HOME/.local/bin:$PATH"\n' + '\n'.join(
        assets[f'first-program/{name}.sh'] for name in ['install', 'project', 'run'])
    assets['first-program/hello.code'] = greeting
    return assets


def render_lesson(site_dir, plan, lesson, previews, assets, examples):
    index = plan.index(lesson)
    content = (site_dir / lesson['source']).read_text()
    neighbors = []
    for position, text in [(index - 1, 'Previous'), (index + 1, 'Next')]:
        if not 0 <= position < len(plan):
            continue
        neighbor = plan[position]
        title = html.escape(neighbor['title'])
        caption = f'← Previous: {title}' if text == 'Previous' else f'Next: {title} →'
        neighbors.append(f'<a href="__ROOT__{neighbor["route"]}" rel="{ "prev" if text == "Previous" else "next"}">{caption}</a>' if neighbor['ready']
                         else f'<span class="lesson-pending">{text}: {title} · coming soon</span>')
    variants = []
    replacements = {
        '__LESSON_LABEL__': label(index, plan), '__LESSON_TITLE__': html.escape(lesson['title']),
        '__LESSON_GOAL__': html.escape(lesson['goal']),
        '__LESSON_OUTLINE__': outline(plan, current=lesson['id']),
        '__LESSON_CONTENT__': content, '__LESSON_NEIGHBORS__': ''.join(neighbors),
    }
    if 'example' in lesson:
        example = next(item for item in previews if item['name'] == lesson['example'])
        variants.append({'name': lesson['id'], 'code': example['code'], 'output': example['output']})
        edit = lesson['edit']
        if example['code'].count(edit['find']) != 1:
            raise ValueError('A lesson edit must match exactly once')
        variants.append({'name': lesson['id'] + '-edit', 'code': example['code'].replace(edit['find'], edit['replace']), 'output': edit['output']})
        replacements.update({'__LESSON_EDIT__': html.escape(edit['replace']), '__LESSON_EDIT_OUTPUT__': html.escape(edit['output'])})
    for step in lesson.get('steps', []):
        example = examples[step['example']]
        variants.append({'name': lesson['id'] + '-' + step['id'], 'code': example['code'], 'output': step['output']})
        for edit_index, edit in enumerate(step.get('edits', [])):
            if example['code'].count(edit['find']) != 1:
                raise ValueError('A step edit must match exactly once')
            variants.append({'name': lesson['id'] + '-' + step['id'] + f'-edit-{edit_index}',
                             'code': example['code'].replace(edit['find'], edit['replace']),
                             'output': edit['output']})
        code_id = f'{lesson["id"]}-{step["id"]}-code'
        panel = (f'<figure class="module-panel lesson-example"><figcaption>{html.escape(step["title"])}</figcaption>'
                 f'<pre class="codeblock" id="{code_id}" tabindex="0">{html.escape(example["code"].strip())}</pre>'
                 f'<div class="lesson-example-actions"><button class="tool-btn" data-copy="{code_id}" hidden>Copy code</button>'
                 f'<a class="btn btn-primary" aria-label="Run this example → {html.escape(step["title"])}" '
                 f'href="__ROOT__playground.html?example={step["example"]}#playground">Run this example →</a></div>'
                 '<p role="status"></p></figure>'
                 f'<div class="lesson-result"><span>Expected output</span><pre>{html.escape(step["output"])}</pre></div>')
        replacements[f'__STEP_{step["id"].upper()}__'] = panel
        replacements[f'__STEP_{step["id"].upper()}_OUTPUT__'] = html.escape(step['output'])
    for step in lesson.get('project', {}).get('steps', []):
        replacements[f'__PROJECT_{step["id"].upper()}__'] = project_panel(lesson, step, assets)
    for check in lesson.get('checks', []):
        variants.append({**check, 'name': lesson['id'] + '-check-' + check['id'],
                         'code': (site_dir / 'lesson-checks' / check['source']).read_text()})
    replacements.update({f'__LESSON_{name}__': html.escape(file_text(assets[path]))
                         for name, path in lesson.get('snippets', {}).items()})
    result = (site_dir / 'lesson.html').read_text()
    for key, value in replacements.items():
        result = result.replace(key, value)
    return result, variants
