# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""Static artifact checks: direct routes, anchors, assets and example preservation."""
import csv
import hashlib
import json
from collections import defaultdict
from statistics import median
import importlib.util
import os
import posixpath
import re
import shutil
import sys
from html.parser import HTMLParser
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock
from urllib.parse import unquote, urlsplit
from xml.etree import ElementTree

sys.path.insert(0, str(Path(__file__).resolve().parent))
import contents
import module_needs
import reference

ROOT = Path(__file__).resolve().parents[1]
# A page for each file of the reference.
REFERENCE = {f'reference/{path.stem}.html' for path in (ROOT / 'docs/reference').glob('*.md')} - {'reference/README.html'}
COMPARISON = json.loads((ROOT / 'site/comparison-data.json').read_text())


class Page(HTMLParser):
    def __init__(self, source):
        super().__init__()
        self.ids = []
        self.links = []
        self.navigation = []
        self.current = []
        self.in_navigation = False
        self.feed(source)

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if 'id' in attrs:
            self.ids.append(attrs['id'])
        if tag == 'nav' and 'site-nav' in attrs.get('class', '').split():
            self.in_navigation = True
        for name in ('href', 'src'):
            if name in attrs:
                self.links.append(attrs[name])
        if self.in_navigation and tag == 'a':
            self.navigation.append(attrs.get('href'))
            if attrs.get('aria-current') == 'page':
                self.current.append(attrs.get('href'))

    def handle_endtag(self, tag):
        if tag == 'nav':
            self.in_navigation = False


class SiteBuild(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory(prefix='code-site-build-')
        cls.dist = Path(cls.temp.name)
        cls.environment = dict(os.environ)
        cls.environment.pop('PLAYGROUND_CODE_WASM_VERSION', None)
        cls.environment.pop('CODE_CLI', None)
        # The catalog's index, from a fixture rather than the newest release:
        # these tests must not depend on the network.
        cls.environment['MODULE_INDEX'] = str(ROOT / 'site/test-modules-index.json')
        subprocess.run(['python3', str(ROOT / 'site/build.py'), str(ROOT), str(cls.dist)],
                       env=cls.environment, check=True, capture_output=True)
        cls.pages = {p.relative_to(cls.dist).as_posix(): Page(p.read_text()) for p in cls.dist.rglob('*.html')}

    @classmethod
    def tearDownClass(cls):
        cls.temp.cleanup()

    def test_direct_pages_share_working_navigation(self):
        self.assertEqual(set(self.pages), {'index.html', 'learn.html', 'playground.html', 'showcase.html', 'docs.html', 'compare.html', 'modules.html', 'catalog.html', 'execution.html', 'memory.html', 'ai.html', 'learn/quick-start.html', 'learn/first-program.html', 'learn/values.html', 'learn/messages.html', 'learn/small-program.html', 'learn/use-a-module.html', 'learn/errors.html', 'learn/tests.html', 'learn/service.html', 'learn/trace.html', '404.html'} | REFERENCE)
        expected = ['index.html', 'reference/why.html', 'learn.html', 'playground.html', 'catalog.html']
        for name, page in self.pages.items():
            prefix = '/' if name == '404.html' else '../' if '/' in name else ''
            self.assertEqual(page.navigation, [prefix + href if not href.startswith('https:') else href for href in expected], name)
            self.assertEqual(len(page.ids), len(set(page.ids)), name)
            self.assertIn('main', page.ids)
            current = 'learn.html' if name.startswith('learn/') or name in REFERENCE or name in ('docs.html', 'execution.html', 'memory.html', 'ai.html') else name
            current = {'modules.html': 'catalog.html', 'reference/why.html': name}.get(name, current)
            self.assertEqual(page.current, [] if name in ('showcase.html', 'compare.html', '404.html') else [prefix + current], name)

    def test_the_showcase_opens_applications_and_never_their_hub(self):
        page = self.pages['showcase.html']
        self.assertIn('showcase.html', self.pages['index.html'].links)
        for link in ['playground.html', 'https://aqua.codeloves.me', 'https://apps.codeloves.me/tictac',
                     'https://github.com/codelovesme/code/blob/main/site/playground.code']:
            self.assertIn(link, page.links)
        self.assertNotIn('', [urlsplit(link).path.strip('/') for link in page.links if 'apps.codeloves.me' in link])
        self.assertTrue((self.dist / 'made-with-code.svg').is_file())

    def test_a_page_asks_for_our_files_by_their_contents(self):
        for name, page in self.pages.items():
            ours = [urlsplit(link) for link in page.links if re.search(r'\.(css|m?js)(\?|$)', link) and not urlsplit(link).netloc]
            self.assertIn('site.css', [Path(url.path).name for url in ours], name)
            for url in ours:
                file = self.dist / Path(url.path).name
                if file.name == 'host.mjs':  # made with the playground's program, not one of ours
                    continue
                self.assertEqual(url.query, 'v=' + hashlib.sha256(file.read_bytes()).hexdigest()[:10], (name, url.path))

    def test_no_page_shows_a_files_licence_line(self):
        for page in self.dist.rglob('*.html'):
            self.assertNotIn('Copyright 2026', page.read_text(), page.name)

    def test_local_links_and_assets_exist_at_github_pages_subpath(self):
        modules = {m['name'] for m in json.loads((ROOT / 'site/test-modules-index.json').read_text())['modules']}
        modules |= {path.name for path in (ROOT / 'crates/modules').iterdir() if path.is_dir()}
        for name, page in self.pages.items():
            for link in page.links:
                url = urlsplit(link)
                if url.scheme or url.netloc:
                    continue
                if name == '404.html':
                    url = url._replace(path=url.path.removeprefix('/'))
                self.assertFalse(url.path.startswith('/'), (name, link))
                target = posixpath.normpath(posixpath.join(posixpath.dirname(name), unquote(url.path))) if url.path else name
                self.assertTrue((self.dist / target).is_file(), (name, link))
                # The catalog draws its modules itself, and opens the one named.
                if target == 'catalog.html' and unquote(url.fragment) in modules:
                    continue
                if url.fragment and target in self.pages:
                    self.assertIn(unquote(url.fragment), self.pages[target].ids, (name, link))

    def test_the_repository_s_own_links_lead_somewhere(self):
        """Every link from one of its files to another, and to a part of it."""
        def prose(path):
            return re.sub(r'^ *```.*?^ *```', '', path.read_text(), flags=re.S | re.M)

        def parts(path):
            return {reference.slug(heading) for heading in re.findall(r'^#+ (.+)$', prose(path), re.M)}

        own = 'https://github.com/codelovesme/code/blob/main/'
        broken = []
        files = subprocess.run(['git', 'ls-files', '--cached', '--others', '--exclude-standard'], cwd=ROOT, text=True,
                               capture_output=True, check=True).stdout.splitlines()
        for name in files:
            if name.startswith('benchmarks/') or not (ROOT / name).is_file() or not name.endswith(('.md', '.html', '.yml')):
                continue
            text = prose(ROOT / name) if name.endswith('.md') else (ROOT / name).read_text()
            self.assertNotRegex(text, r'github\.com/codelovesme/code(/blob/[^/ ]+/README\.md)?#', name)
            links = re.findall(re.escape(own) + r'[^\s)"\']+', text)
            if name.endswith('.md'):
                links += [link for link in re.findall(r'\]\(([^)\s]+)\)', re.sub(r'(`+)[^`]+\1', '`', text))]
            for link in links:
                path, _, part = link.removeprefix(own).partition('#')
                if ':' in path:
                    continue
                base = ROOT if link.startswith(own) else (ROOT / name).parent
                there = (base / unquote(path)).resolve() if path else ROOT / name
                if not there.exists() or part and there.suffix == '.md' and part not in parts(there):
                    broken.append((name, link))
        self.assertEqual(broken, [])

    def test_the_reference_draws_what_it_knows(self):
        def draw(text):
            return [shape for _, shape in reference.blocks(text.splitlines())]

        self.assertEqual(draw('a `|` and `` `b` ``, **bold `*`**, *so*, 2 * 3 * 4 < 5'), [
            '<p>a <code>|</code> and <code>`b`</code>, <strong>bold <code>*</code></strong>, <em>so</em>, 2 * 3 * 4 &lt; 5</p>'])
        self.assertEqual(draw('[a `b`](values.md#equality) and [c](../../src/ast.rs)'), [
            '<p><a href="values.html#equality">a <code>b</code></a> and '
            '<a href="https://github.com/codelovesme/code/blob/main/src/ast.rs">c</a></p>'])
        self.assertIn('<td><code>a|b</code></td>', draw('| x | y |\n|---|---|\n| `a\\|b` | z |')[0])
        self.assertEqual(draw('- one\n  more\n- two'), ['<ul>\n<li>one\nmore</li>\n<li>two</li>\n</ul>'])
        for unknown in ('> quoted', '    indented', '![picture](x.png)', '<b>'):
            with self.assertRaises(ValueError):
                draw(unknown)

    def test_a_page_with_parts_lists_them(self):
        listed = contents.headings(
            '<header class="page-intro"><h2 id="not-this">No</h2></header>'
            '<section id="one"><h2>The <code>first</code>.</h2><h3>No address</h3><article id="under"><h3>Under it</h3></article></section>'
            '<h2 id="two">Two</h2><h2>No address</h2>'
        )
        self.assertEqual(listed, [("one", "The first", [("under", "Under it")]), ("two", "Two", [])])
        self.assertEqual(contents.beside('<h2 id="only">Only</h2>'), '<h2 id="only">Only</h2>')
        for path in sorted(self.dist.rglob("*.html")):
            source = path.read_text()
            links = re.findall(r'href="#([^"]+)"', source.partition('id="page-contents"')[2].partition("</nav>")[0])
            for link in links:
                self.assertEqual(source.count(f' id="{link}"'), 1, f"{path.name}#{link}")
            # A page's own address for a part it lists is where a reader lands.
            self.assertEqual(len(links), len(set(links)), path.name)
        for name in ("docs", "compare", "learn", "learn/values", "reference/why", "reference/types"):
            self.assertIn('id="page-contents"', (self.dist / f"{name}.html").read_text(), name)
        for name in ("index", "playground"):
            self.assertNotIn('id="page-contents"', (self.dist / f"{name}.html").read_text(), name)

    def test_the_reference_s_pictures(self):
        folder = Path(reference.PICTURES) / "images"
        shown = set()
        for page in sorted((ROOT / reference.HERE).glob("*.md")):
            for alt, name in re.findall(r"^!\[(.*)\]\(images/(.+)\)$", page.read_text(), re.M):
                self.assertTrue(alt.endswith("."), f"{page.name}: {name} says nothing to who cannot see it")
                ElementTree.parse(folder / name)
                self.assertTrue((self.dist / "reference/images" / name).is_file(), name)
                shown.add(name)
        self.assertEqual(shown, {path.name for path in folder.iterdir()})

    def test_crawler_metadata_and_share_image(self):
        class Head(HTMLParser):
            def __init__(self, source):
                super().__init__()
                self.meta = defaultdict(list)
                self.canonical = []
                self.feed(source)

            def handle_starttag(self, tag, attrs):
                attrs = dict(attrs)
                if tag == 'meta':
                    self.meta[attrs.get('property', attrs.get('name'))].append(attrs.get('content'))
                if tag == 'link' and attrs.get('rel') == 'canonical':
                    self.canonical.append(attrs['href'])

        base = 'https://code.codeloves.me/'
        for route in self.pages:
            head = Head((self.dist / route).read_text())
            canonical = base + ('' if route == 'index.html' else route)
            self.assertEqual(head.canonical, [canonical])
            self.assertEqual(head.meta['og:url'], [canonical])
            self.assertEqual(head.meta['og:title'], head.meta['twitter:title'])
            self.assertEqual(head.meta['og:description'], head.meta['description'])
            self.assertEqual(head.meta['og:image'], [base + 'share-code.png'])
            self.assertEqual(head.meta['og:image:alt'], head.meta['twitter:image:alt'])
            self.assertEqual(head.meta['twitter:card'], ['summary_large_image'])
        image = (self.dist / 'share-code.png').read_bytes()
        self.assertEqual(image[:8], b'\x89PNG\r\n\x1a\n')
        self.assertEqual((int.from_bytes(image[16:20], 'big'), int.from_bytes(image[20:24], 'big')), (1200, 630))
        self.assertLess(len(image), 1_000_000)

    def test_the_sitemap_lists_the_pages_that_exist(self):
        base = 'https://code.codeloves.me/'
        sitemap = ElementTree.parse(self.dist / 'sitemap.xml').getroot()
        listed = {loc.text for loc in sitemap.iter('{http://www.sitemaps.org/schemas/sitemap/0.9}loc')}
        self.assertEqual(listed, {base + ('' if route == 'index.html' else route) for route in self.pages if route != '404.html'})
        self.assertIn(f'Sitemap: {base}sitemap.xml', (self.dist / 'robots.txt').read_text())

    def test_every_promised_address_is_there(self):
        addresses = json.loads((ROOT / 'site/addresses.json').read_text())
        for route in [*addresses['promised'], *addresses['moved'], *addresses['moved'].values()]:
            self.assertTrue((self.dist / route).is_file(), f'{route} is promised in site/addresses.json')
        self.assertFalse(set(addresses['moved']) & self.pages.keys(), 'a moved page is still built')

    def test_a_moved_page_forwards(self):
        spec = importlib.util.spec_from_file_location('build', ROOT / 'site/build.py')
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(sys, 'path', [str(ROOT / 'site'), *sys.path]):
            build = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(build)
            directory = Path(directory)
            (directory / 'addresses.json').write_text('{"moved": {"old/name.html": "learn.html"}}')
            build.write_addresses(directory, directory, {'learn': None})
            page = (directory / 'old/name.html').read_text()
        self.assertIn('content="0; url=https://code.codeloves.me/learn.html"', page)

    def test_the_site_has_one_address(self):
        named = subprocess.run(['git', 'grep', '-hoiE', r'https?://[a-z0-9.-]*github\.io[^ )"\'`<>;]*', '--', ':!benchmarks'],
                               cwd=ROOT, text=True, capture_output=True, check=True).stdout.split()
        # What the tree-sitter grammar's files name as their format is not ours,
        # and the package manager has a site of its own.
        ours = [link for link in named if not link.startswith(('https://tree-sitter.github.io/', 'https://codelovesme.github.io/cdlvsm/'))]
        for link in ours:
            self.assertTrue(link.startswith('https://code.codeloves.me'), link)

    def test_reference_and_gallery_are_not_rendered_on_homepage(self):
        home = (self.dist / 'index.html').read_text()
        self.assertNotIn('id="examples-data"', home)
        self.assertNotIn('id="ex-grid"', home)
        self.assertNotIn('id="embedding"', home)
        for anchor in ['features', 'packages', 'cli', 'applications', 'embedding', 'code-modules', 'native-modules', 'publishing']:
            self.assertIn(anchor, self.pages['docs.html'].ids)
        for anchor in ['playground', 'examples', 'source', 'output', 'run']:
            self.assertIn(anchor, self.pages['playground.html'].ids)
        for anchor in ['performance', 'memory', 'fit']:
            self.assertIn(anchor, self.pages['compare.html'].ids)

    def test_previews_are_checked_real_examples(self):
        examples = json.loads((self.dist / 'examples.json').read_text())
        self.assertEqual([example['name'] for example in examples], [row[1] for row in json.loads((ROOT / 'site/gallery.json').read_text())])
        self.assertTrue(all(example['title'] and example['description'] for example in examples))
        by_name = {example['name']: example for example in examples}
        previews = json.loads((self.dist / 'demos.json').read_text())
        self.assertTrue(3 <= len(previews) <= 6)
        self.assertEqual(len({preview['name'] for preview in previews}), len(previews))
        for preview in previews:
            self.assertTrue(preview['title'])
            self.assertTrue(preview['description'])
            self.assertEqual(preview['code'], by_name[preview['name']]['code'])
            self.assertIn('output', preview)

    def test_a_wrong_address_has_a_page_of_its_own(self):
        # It is shown at any address, however deep.
        page = self.pages['404.html']
        self.assertTrue(all(re.match('/|#|https:', link) for link in page.links), page.links)
        self.assertNotIn('404', (self.dist / 'sitemap.xml').read_text())

    def test_performance_numbers_match_raw_samples(self):
        # Verify against raw launches, independently of the JSON summaries used
        # by the renderer. A scale/unit error or stale edited number must fail.
        class Numbers(HTMLParser):
            def __init__(self, source):
                super().__init__()
                self.key = None
                self.values = {}
                self.in_broader = False
                self.broad_order = []
                self.feed(source)

            def handle_starttag(self, tag, attrs):
                if tag == 'table' and dict(attrs).get('id') == 'broader-native-results':
                    self.in_broader = True
                if tag == 'span':
                    self.key = dict(attrs).get('data-evidence')
                    if self.in_broader and self.key:
                        parts = self.key.split('|')
                        if parts[2] == 'Code release':
                            self.broad_order.append(parts[1])

            def handle_data(self, data):
                if self.key:
                    self.values[tuple(self.key.split('|'))] = data

            def handle_endtag(self, tag):
                if tag == 'table':
                    self.in_broader = False
                if tag == 'span':
                    self.key = None

        groups = defaultdict(list)
        raw = ROOT / Path(COMPARISON['comparison']).parent / 'samples.csv'
        with raw.open() as source:
            for row in csv.DictReader(source):
                groups[row['group'], row['workload'], row['mode']].append(row)
        pilot_raw = ROOT / Path(COMPARISON['history']).parent / 'samples.csv'
        with pilot_raw.open() as source:
            for row in csv.DictReader(source):
                groups['history', row['workload'], row['mode']].append(row)
        page = Numbers((self.dist / 'compare.html').read_text())
        self.assertGreater(len(page.values), 40)
        for (group, workload, mode, metric), displayed in page.values.items():
            samples = groups[group, workload, mode]
            metric, _, statistic = metric.partition('-')
            field, scale = ('elapsed_seconds', 1000) if metric == 'time' else ('peak_rss_kib', 1 / 1024)
            aggregate = {'min': min, 'max': max}.get(statistic, median)
            expected = aggregate(float(row[field]) for row in samples) * scale
            self.assertEqual(displayed, f'{expected:.3f}', (group, workload, mode, metric))
        self.assertIn(('prebuilt', 'snapshots', 'Rust Rc COW', 'rss'), page.values)
        self.assertIn(('compile', 'sum_squares', 'Code release', 'rss'), page.values)
        workloads = {'binary_trees', 'dictionary', 'points', 'spectral_norm', 'string_build'}

        def measured_ratio(workload):
            times = {mode: median(float(row['elapsed_seconds']) for row in groups['prebuilt', workload, mode])
                     for mode in ['Code release', 'C O2', 'Rust O3']}
            return times['Code release'] / min(times['C O2'], times['Rust O3'])

        self.assertEqual(page.broad_order, sorted(workloads, key=measured_ratio))
        rendered = (self.dist / 'compare.html').read_text()
        code_time = median(float(x['elapsed_seconds']) for x in groups['history', 'config_64k', 'Code automatic'])
        rust_time = median(float(x['elapsed_seconds']) for x in groups['history', 'config_64k', 'Rust eager'])
        self.assertIn(f'{rust_time / code_time:.2f}× as fast', rendered)
        document_time = median(float(x['elapsed_seconds']) for x in groups['history', 'document_1m', 'Code automatic'])
        rust_document = median(float(x['elapsed_seconds']) for x in groups['history', 'document_1m', 'Rust shared'])
        self.assertIn(f'{document_time / rust_document:.2f}× the time', rendered)
        self.assertIn(COMPARISON['release'], rendered)
        self.assertIn('785 measurements', rendered)
        self.assertNotIn('__PERF_', rendered)


    def test_only_ready_lessons_are_published_and_linked(self):
        plan = json.loads((ROOT / 'site/lessons.json').read_text())
        for lesson in plan:
            self.assertEqual((self.dist / lesson['route']).exists(), lesson['ready'])
            if not lesson['ready']:
                for page in self.pages.values():
                    self.assertFalse(any(urlsplit(href).path.endswith(lesson['route']) for href in page.links))
        self.assertIn('hello, world', (self.dist / 'learn.html').read_text())
        self.assertIn('hello, Ada', (self.dist / 'learn/quick-start.html').read_text())
        variants = json.loads((self.dist / 'lesson-examples.json').read_text())
        self.assertTrue({'hello, world', 'hello, Ada'} <= {row['output'] for row in variants})
        self.assertEqual(next(row['output'] for row in variants if row['name'] == 'values-solution'), '4 apples\n3 milk\nsaved: 2 apples')

    def test_lesson_navigation_follows_readiness_and_withdraws_old_pages(self):
        # Simulate the next task's publication, without shipping a draft lesson.
        with tempfile.TemporaryDirectory(prefix='code-lessons-publish-') as directory:
            repo = Path(directory) / 'repo'
            shutil.copytree(ROOT / 'site', repo / 'site', ignore=shutil.ignore_patterns('__pycache__'))
            (repo / 'tests').mkdir()
            for fixture in (ROOT / 'tests').glob('*.code'):
                shutil.copyfile(fixture, repo / 'tests' / fixture.name)
            shutil.copytree(ROOT / 'docs/reference', repo / 'docs/reference')
            shutil.copytree(ROOT / 'skills', repo / 'skills')
            for filename in ['.github/workflows/pages.yml', 'community/modules.json', COMPARISON['comparison'], COMPARISON['history']]:
                destination = repo / filename
                destination.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(ROOT / filename, destination)
            plan = json.loads((repo / 'site/lessons.json').read_text())
            upcoming = next((index for index, lesson in enumerate(plan) if not lesson['ready']), len(plan) - 1)
            plan[upcoming]['ready'] = True
            (repo / 'site' / plan[upcoming]['source']).write_text('<section><h2>A ready lesson fixture</h2></section>')
            manifest = repo / 'site/lessons.json'
            manifest.write_text(json.dumps(plan))
            dist = Path(directory) / 'dist'
            command = ['python3', str(repo / 'site/build.py'), str(repo), str(dist)]
            subprocess.run(command, env=self.environment, check=True, capture_output=True)
            previous = plan[upcoming - 1]
            following = plan[upcoming + 1] if upcoming + 1 < len(plan) else None
            published = (dist / plan[upcoming]['route']).read_text()
            neighbor = (dist / previous['route']).read_text()
            self.assertIn(f'href="../{previous["route"]}" rel="prev"', published)
            self.assertIn(f'href="../{plan[upcoming]["route"]}" rel="next"', neighbor)
            if following:
                self.assertNotIn(f'href="../{following["route"]}"', published)
            else:
                self.assertNotIn('rel="next"', published)
            for asset, example in plan[upcoming].get('downloads', {}).items():
                self.assertEqual((dist / 'lesson-examples' / asset).read_bytes(),
                                 (repo / 'site/examples' / f'{example}.code').read_bytes())
            plan[upcoming]['ready'] = False
            manifest.write_text(json.dumps(plan))
            subprocess.run(command, env=self.environment, check=True, capture_output=True)
            self.assertFalse((dist / plan[upcoming]['route']).exists())
            for asset in plan[upcoming].get('downloads', {}):
                self.assertFalse((dist / 'lesson-examples' / asset).exists())
            self.assertNotIn(f'href="../{plan[upcoming]["route"]}"', (dist / previous['route']).read_text())
            # Withdrawing lesson 1 also withdraws its generated command bundle.
            plan[1]['ready'] = False
            manifest.write_text(json.dumps(plan))
            subprocess.run(command, env=self.environment, check=True, capture_output=True)
            self.assertFalse((dist / 'lesson-examples/first-program/start.sh').exists())
            self.assertFalse((dist / 'learn/first-program.html').exists())

    def test_a_community_module_is_listed_as_one(self):
        import build
        with tempfile.TemporaryDirectory() as root:
            (Path(root) / 'community').mkdir()
            entry = {'version': '1.0.0', 'description': 'Greets.', 'handlers': ['Greet'], 'platforms': ['linux-x86_64'],
                     'manifest': 'https://github.com/someone/code-module-greet/releases/download/v1.0.0/greet.json', 'sha256': '0' * 64}
            (Path(root) / 'community/modules.json').write_text(json.dumps({'modules': {'greet': entry}}))
            listed, = build.community_modules(Path(root))
        self.assertEqual((listed['name'], listed['runs'], listed['community']),
                         ('greet', 'machine', 'https://github.com/someone/code-module-greet'))

    def test_module_catalog_is_built_from_the_release_index(self):
        catalog = (self.dist / 'catalog.html').read_text()
        self.assertRegex(catalog, r'<script type="module" src="catalog\.mjs\?v=\w+"></script>')
        self.assertIn('id="catalog-list"', catalog)
        self.assertTrue((self.dist / 'catalog.mjs').exists())
        self.assertEqual(json.loads((self.dist / 'modules-index.json').read_text()),
                         json.loads((ROOT / 'site/test-modules-index.json').read_text()))
        self.assertIn('data-filter="community"', catalog)
        for module in json.loads((self.dist / 'modules-index.json').read_text())['modules']:
            self.assertIn(f'<a href="#{module["name"]}">{module["name"]}</a>', catalog)
        # A new module says what it is for, and no need names one that is gone.
        ours = {path.parent.name for path in (ROOT / 'crates/modules').glob('*/Cargo.toml')}
        needs = [name for *_, names in module_needs.NEEDS for name in names.split()]
        self.assertEqual((sorted(needs), len(needs)), (sorted(ours), len(set(needs))))
        self.assertIn('href="catalog.html"', (self.dist / 'modules.html').read_text())
        self.assertIn('href="catalog.html"', (self.dist / 'docs.html').read_text())

    def test_a_module_has_the_page_its_release_describes(self):
        """The contract is read from the release's tag, not from this checkout."""
        spec = importlib.util.spec_from_file_location('site_build', ROOT / 'site/build.py')
        with mock.patch.object(sys, 'path', [str(ROOT / 'site'), *sys.path]):
            build = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(build)
        with tempfile.TemporaryDirectory(prefix='code-site-modules-') as temp:
            repo = Path(temp)
            contract = repo / 'crates/modules/box/contract.json'
            contract.parent.mkdir(parents=True)
            git = ['git', '-C', temp, '-c', 'user.name=t', '-c', 'user.email=t@example.com']
            subprocess.run([*git, 'init', '-q'], check=True)
            for handler, tag in (('Put', 'v9.9.9'), ('Ahead', None)):
                contract.write_text(json.dumps({'schema_version': 2, 'handler_contracts': [{'name': handler, 'fields': [], 'other_answers': True}]}))
                subprocess.run([*git, 'add', 'crates'], check=True)
                subprocess.run([*git, 'commit', '-qm', handler], check=True)
                if tag:
                    subprocess.run([*git, 'tag', tag], check=True)
            # Stands in for `code doc`: prints the manifest it was handed.
            cli = repo / 'cli'
            cli.write_text('#!/bin/sh\ncat "$2"\n')
            cli.chmod(0o755)
            index = {'version': '9.9.9', 'modules': [{'name': 'box', 'version': '9.9.9', 'setup': None}]}
            with mock.patch.dict(os.environ, {'CODE_CLI': str(cli)}):
                pages = build.module_pages(repo, index)
            self.assertIn('"Put"', pages['box'])
            self.assertNotIn('"Ahead"', pages['box'])
            with mock.patch.dict(os.environ):
                os.environ.pop('CODE_CLI', None)
                self.assertEqual(build.module_pages(repo, index), {})

    def test_rebuilding_is_deterministic(self):
        before = {str(p.relative_to(self.dist)): p.read_bytes() for p in self.dist.rglob('*') if p.is_file()}
        subprocess.run(['python3', str(ROOT / 'site/build.py'), str(ROOT), str(self.dist)],
                       env=self.environment, check=True, capture_output=True)
        self.assertEqual(before, {str(p.relative_to(self.dist)): p.read_bytes() for p in self.dist.rglob('*') if p.is_file()})


if __name__ == '__main__':
    unittest.main()
