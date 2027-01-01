import { test } from 'node:test';
import assert from 'node:assert/strict';
import { isValidVideoUrl, mediaInfo, mediaLinks, parseQueue, queueSummary, runQueue, sessionRequest, startDownload } from './download.js';

test('accepts HTTP media links without credentials', () => {
    assert.equal(isValidVideoUrl('https://example.org/watch?v=test'), true);
    for (const value of ['bad', 'https://', 'http:///a', 'https://a:0', 'https://a/\x00', 'https://a b', 'https://a\\b', 'http://user@example.org', 'file:///media']) {
        assert.equal(isValidVideoUrl(value), false);
    }
});

test('uses the current origin and proxy prefix for preview, preserving public links for sharing', () => {
    const shared = 'https://files.example.org/public/files/123/Caf%C3%A9%20%23one.m4a';
    const expected = {
        name: 'Café #one.m4a',
        file: 'https://example.org/snatchr/files/123/Caf%C3%A9%20%23one.m4a',
        audio: true,
        link: shared
    };
    assert.deepEqual(mediaLinks(shared, 'https://example.org/snatchr/?q=ignored'), expected);
    assert.deepEqual(mediaLinks(shared, 'https://example.org/snatchr'), expected);
});

test('copies a usable link for a wildcard address', () => {
    const links = mediaLinks('http://0.0.0.0:3000/files/movie/output.mp4', 'https://example.org/');
    assert.equal(links.audio, false);
    assert.equal(links.link, 'https://example.org/files/movie/output.mp4');
});

test('rejects unexpected URLs and encoded separators in file paths', () => {
    for (const value of [
        'javascript:alert(1)//files/id/movie.mp4', 'file:///files/id/movie.mp4',
        '/not-files/id/movie.mp4', '/files/%2Fsecret/movie.mp4', '/files/id/%5Csecret',
        '/files/id/.hidden', '/files/id/name.mp4?stream=true', '/files/id/%00.mp4',
    ]) {
        assert.throws(() => mediaLinks(value, 'https://example.org/'));
    }
});

test('validates the whole batch and skips duplicates before the first request', () => {
    assert.deepEqual(parseQueue(' https://one.org \r\n\nhttps://two.org\nhttps://one.org '), [
        'https://one.org', 'https://two.org'
    ]);
    assert.throws(() => parseQueue('  \n'));
    assert.throws(() => parseQueue('https://one.org\nfile:///invalid'));
    const links = Array.from({ length: 11 }, (_, i) => 'https://one.org/' + i);
    assert.throws(() => parseQueue(links.join('\n')));
    assert.deepEqual(parseQueue(links.slice(1).join('\n')), links.slice(1));
});

test('a failed item does not stop later requests or retry successful links', async () => {
    const urls = ['https://one.org', 'https://two.org', 'https://three.org'];
    const requests = [];
    const result = await runQueue(urls, async (url, index) => {
        requests.push('start ' + index);
        await Promise.resolve();
        requests.push('finish ' + index);
        if (index === 1) throw new Error('Unavailable');
    }, new AbortController().signal);
    assert.deepEqual(requests, ['start 0', 'finish 0', 'start 1', 'finish 1', 'start 2', 'finish 2']);
    assert.deepEqual(result.remaining, [urls[1]]);
    assert.deepEqual(result.errors, ['2. two.org · Unavailable']);
});

test('stopping a queue preserves failed and pending links without cancelling the current file', async () => {
    const urls = ['https://one.org', 'https://two.org', 'https://three.org'];
    const queue = new AbortController();
    const requests = [];
    const result = await runQueue(urls, async (url, index) => {
        requests.push(url);
        if (!index) throw new Error('Unavailable');
        queue.abort();
    }, queue.signal);
    assert.deepEqual(requests, urls.slice(0, 2));
    assert.deepEqual(result.remaining, [urls[0], urls[2]]);
});

test('only sign-in sends the token and never redirects it or adds it to a URL', () => {
    const page = 'https://example.org/snatchr/?tab=downloads';
    const credential = crypto.randomUUID();
    for (const method of ['GET', 'POST', 'DELETE']) {
        const request = sessionRequest(page, method, credential);
        assert.equal(request.method, method);
        assert.equal(request.url, 'https://example.org/snatchr/session');
        assert.equal(request.mode, 'same-origin');
        assert.equal(request.redirect, 'error');
        assert.equal(request.cache, 'no-store');
        assert.equal(request.headers.has('authorization'), method === 'POST');
        assert.equal(request.body, null);
    }
});

const page = 'https://example.org/snatchr/';
const source = 'https://media.example.org/movie';
const jobId = crypto.randomUUID();
const accepted = () => Response.json({ job_id: jobId, status: 'running' }, {
    status: 202, headers: { Location: 'https://other.example.org/' }
});
const immediate = async () => {};

test('accepts synchronous download responses without polling or deleting a job', async () => {
    const calls = [];
    const task = startDownload(page, source, async (url, options) => {
        calls.push(url.href);
        assert.equal(options.headers.Prefer, 'respond-async');
        assert.deepEqual(JSON.parse(options.body), { url: source });
        return Response.json({ success: true });
    }, immediate);
    assert.deepEqual(await (await task.result).json(), { success: true });
    await task.cancel();
    assert.deepEqual(calls, [page + 'download']);
});

test('polls the same-origin job and retries transient reads without resubmitting', async () => {
    const calls = [];
    const intervals = [];
    const task = startDownload(page, source, async (url, options) => {
        calls.push(url.href);
        assert.equal(options.mode, 'same-origin');
        assert.equal(options.redirect, 'error');
        if (calls.length === 1) return accepted();
        assert.equal(options.body, undefined);
        if (calls.length === 2) throw new TypeError('offline');
        if (calls.length === 3) return new Response(null, { status: 502 });
        if (calls.length === 4) return accepted();
        return new Response(null, { status: 401 });
    }, async ms => intervals.push(ms));
    assert.equal((await task.result).status, 401);
    assert.deepEqual(intervals, [150, 1200, 1200, 1200]);
    assert.deepEqual(calls, [page + 'download', ...Array(4).fill(page + 'jobs/' + jobId)]);
});

test('limits retry attempts and rejects unexpected job paths', async () => {
    let polls = 0;
    const unavailable = startDownload(page, source, async (url, options) => {
        if (options.method === 'POST') return accepted();
        polls++;
        return new Response(null, { status: 503 });
    }, immediate);
    assert.equal((await unavailable.result).status, 503);
    assert.equal(polls, 4);

    const invalid = startDownload(page, source, async () => {
        return Response.json({ job_id: '../bad', status: 'running' }, { status: 202 });
    }, immediate);
    await assert.rejects(invalid.result, /invalid download job/);
});

test('explicit cancellation stops polling and deletes the job even during a delay', async () => {
    let release;
    let started;
    const calls = [];
    const pending = new Promise(resolve => { started = resolve; });
    const task = startDownload(page, source, async (url, options) => {
        calls.push([url.href, options.method]);
        if (options.method === 'POST') return accepted();
        throw new TypeError('unreachable');
    }, () => new Promise(resolve => { release = resolve; started(); }));
    await pending;
    assert.equal(await task.cancel(), false);
    release();
    await assert.rejects(task.result, { name: 'AbortError' });
    assert.deepEqual(calls, [[page + 'download', 'POST'], [page + 'jobs/' + jobId, 'DELETE']]);
});

test('a completed async job returns the original download result', async () => {
    const completed = { success: true, cached: true, file_url: page + 'files/id/movie.mp4' };
    const task = startDownload(page, source, async (url, options) => {
        return options.method === 'POST' ? accepted() : Response.json(completed);
    }, immediate);
    assert.deepEqual(await (await task.result).json(), completed);
});

test('link counter, duplicate hints and limits match the submitted queue', () => {
    const link = 'https://example.org/first';
    assert.deepEqual(queueSummary(' \n '), { count: 0, tip: 'Up to 10 links', overLimit: false });
    assert.deepEqual(queueSummary(link), { count: 1, tip: 'Up to 10 links', overLimit: false });
    const lines = [link, '  ' + link, '', 'https://example.org/second'].join('\r\n');
    assert.deepEqual(queueSummary(lines), { count: 2, tip: '1 duplicate skipped', overLimit: false });
    assert.equal(queueSummary(lines).count, parseQueue(lines).length);
    const batch = Array.from({ length: 10 }, (_, i) => 'https://example.org/' + i).join('\n');
    assert.deepEqual(queueSummary(batch), { count: 10, tip: 'Up to 10 links', overLimit: false });
    assert.deepEqual(queueSummary(batch + '\n' + link), {
        count: 11, tip: 'Remove 1 link to continue', overLimit: true
    });
});

test('validation reports the physical line without echoing the link', () => {
    const text = '\nhttps://example.org/first\r\n \r\nhttps://example.org/first\nfile:///private';
    assert.throws(() => parseQueue(text), error => error.message.includes('line 5.') && !error.message.includes('private'));
    assert.throws(() => parseQueue('\n  '), /Paste a video or audio link/);
});

test('only accepted jobs enable immediate cancellation and overlapping cancels share one DELETE', async () => {
    let release;
    const waiting = new Promise(resolve => { release = resolve; });
    let confirm;
    const enabled = new Promise(resolve => { confirm = resolve; });
    const calls = [];
    const task = startDownload(page, source, async (url, options) => {
        calls.push(options.method);
        if (options.method === 'POST') return accepted();
        return new Response(null, { status: 204 });
    }, () => waiting, confirm);
    await enabled;
    assert.deepEqual(await Promise.all([task.cancel(), task.cancel()]), [true, true]);
    release();
    await assert.rejects(task.result, { name: 'AbortError' });
    assert.deepEqual(calls, ['POST', 'DELETE']);

    const sync = startDownload(page, source, async () => Response.json({ success: true }),
        immediate, () => assert.fail('Synchronous result cannot be cancelled'));
    await sync.result;
});

test('cancelling a job preserves current and pending links without a raw browser error', async () => {
    const controller = new AbortController();
    const links = [source, 'https://example.org/next'];
    const result = await runQueue(links, async () => {
        controller.abort();
        throw new DOMException('Cancelled', 'AbortError');
    }, controller.signal);
    assert.deepEqual(result, { remaining: links, errors: [] });
});

test('media details use preview dimensions and duration without disclosing URL paths or parameters', () => {
    const video = { source: 'https://media.example.org/watch/123?q=private', audio: false };
    assert.equal(mediaInfo(video), 'Video · media.example.org');
    assert.equal(mediaInfo(video, { duration: Infinity, videoWidth: 0 }), 'Video · media.example.org');
    assert.equal(mediaInfo(video, { videoWidth: 1080, videoHeight: 1920, duration: 3599.9 }),
        'Video · media.example.org · 1080 × 1920 · 1:00:00');
    assert.equal(mediaInfo({ ...video, audio: true }, { duration: 123.2 }), 'Audio · media.example.org · 2:03');
});

test('a late poll cannot report an expired session after its queue was cancelled', async () => {
    let notify;
    const polling = new Promise(resolve => { notify = resolve; });
    let deliver;
    const reply = new Promise(resolve => { deliver = resolve; });
    const task = startDownload(page, source, async (url, options) => {
        if (options.method === 'POST') return accepted();
        if (options.method === 'DELETE') return new Response(null, { status: 204 });
        notify();
        return reply;
    }, immediate);
    await polling;
    assert.equal(await task.cancel(), true);
    deliver(new Response(null, { status: 401 }));
    await assert.rejects(task.result, { name: 'AbortError' });
});
