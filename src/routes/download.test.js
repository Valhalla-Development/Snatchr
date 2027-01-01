import { test } from 'node:test';
import assert from 'node:assert/strict';
import { isValidVideoUrl, mediaLinks, parseQueue, runQueue, sessionRequest } from './download.js';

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
