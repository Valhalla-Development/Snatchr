import { test } from 'node:test';
import assert from 'node:assert/strict';
import { isValidVideoUrl, mediaLinks } from './download.js';

test('accepts HTTP media links without credentials', () => {
    assert.equal(isValidVideoUrl('https://example.org/watch?v=test'), true);
    for (const value of ['bad', 'https://', 'https://a b', 'https://a\\b', 'http://user@example.org', 'file:///media']) {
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
