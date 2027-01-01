// Resolve the UI and its API under the same prefix, including proxy mounts.
function localUrl(path, page = location.href) {
    const base = new URL(page);
    if (!base.pathname.endsWith('/')) base.pathname += '/';
    return new URL(path, base);
}

export function isValidVideoUrl(url) {
    if (!/^https?:\/\//i.test(url) || /[\s\\]/.test(url)) return false;
    try {
        const u = new URL(url);
        return Boolean(u.hostname) && !u.username && !u.password;
    } catch {
        return false;
    }
}

const MAX_LINKS = 10;

function uniqueLinks(text) {
    const lines = text.split(/\r\n?|\n/).map(line => line.trim());
    return [...new Set(lines.filter(Boolean))];
}

export function parseQueue(text) {
    const urls = uniqueLinks(text);
    if (urls.length > MAX_LINKS) throw new Error('Submit up to 10 links at a time.');
    if (!urls.length || !urls.every(isValidVideoUrl)) {
        throw new Error('Use one HTTP or HTTPS link per line, without credentials.');
    }
    return urls;
}

// Wait for each request before starting the next. Stopping leaves the current
// request intact and puts failed and unstarted links back in their original order.
export async function runQueue(urls, processLink, signal) {
    const remaining = [];
    const errors = [];
    for (const [index, url] of urls.entries()) {
        if (signal.aborted) {
            remaining.push(...urls.slice(index));
            break;
        }
        try {
            await processLink(url, index);
        } catch (error) {
            remaining.push(url);
            const prefix = urls.length > 1 ? (index + 1) + '. ' + new URL(url).hostname + ' · ' : '';
            const reason = error instanceof TypeError
                ? 'Cannot reach the server. Check the connection and try again.'
                : error.message;
            errors.push(prefix + reason);
        }
    }
    return { remaining, errors };
}

export function mediaLinks(value, page) {
    // Never send preview requests or session cookies to an external URL.
    // Preserve EXTERNAL_URL for sharing and replace wildcard bind addresses.
    const external = new URL(value, page);
    const match = external.pathname.match(/\/files\/([^/]+)\/([^/]+)$/);
    if (!match || !isValidVideoUrl(external.href) || external.search || external.hash) {
        throw new Error('Invalid file URL');
    }
    const [id, name] = match.slice(1).map(decodeURIComponent);
    if ([id, name].some(part => part.startsWith('.') || /[\/\\\x00-\x1f\x7f]/.test(part))) {
        throw new Error('Invalid file path');
    }
    const file = localUrl('files/' + encodeURIComponent(id) + '/' + encodeURIComponent(name), page);
    const link = ['0.0.0.0', '[::]'].includes(external.hostname) ? file.href : external.href;
    const audio = /\.(m4a|mp3|opus|ogg|wav|flac|aac)$/i.test(name);
    return { name, audio, link, file: file.href };
}

function init() {
    const byId = id => document.getElementById(id);
    const form = byId('downloadForm');
    const input = byId('videoUrl');
    const submit = byId('downloadBtn');
    const result = byId('result');
    const loading = byId('loading');
    const paste = byId('pasteBtn');
    const notice = byId('notice');
    const preview = byId('preview');
    const history = [];
    const stop = byId('stopQueue');
    let selected;
    let queue;

    // Check on return to the tab instead of polling a hidden page.
    let checking = false;
    async function checkHealth() {
        if (checking || document.hidden) return;
        checking = true;
        const controller = new AbortController();
        const timer = setTimeout(() => controller.abort(), 5000);
        let status = 'offline';
        try {
            const res = await fetch(localUrl('health'), { cache: 'no-store', signal: controller.signal });
            if (res.ok && (await res.json()).status === 'healthy') status = 'online';
        } catch {
            // Keep the form usable even if health checks are unavailable.
        } finally {
            clearTimeout(timer);
            checking = false;
            byId('statusPill').dataset.state = status;
            byId('statusText').textContent = status;
        }
    }
    checkHealth();
    setInterval(checkHealth, 30000);
    document.addEventListener('visibilitychange', checkHealth);

    // Press "/" anywhere outside a text field to jump to the URL field.
    document.addEventListener('keydown', event => {
        if (event.key === '/' && !event.metaKey && !event.ctrlKey && !event.altKey
            && !event.target.matches('input, textarea, [contenteditable]')) {
            event.preventDefault();
            input.focus();
        }
    });

    // --- Elapsed time while the hamster runs ---
    let elapsedTimer = null;
    function startElapsed() {
        const el = byId('loaderElapsed');
        const startedAt = Date.now();
        el.textContent = '0s';
        elapsedTimer = setInterval(() => {
            const total = Math.floor((Date.now() - startedAt) / 1000);
            const mins = Math.floor(total / 60);
            const secs = total % 60;
            el.textContent = mins > 0 ? mins + 'm ' + secs + 's' : secs + 's';
        }, 1000);
    }
    function stopElapsed() {
        if (elapsedTimer) { clearInterval(elapsedTimer); elapsedTimer = null; }
    }

    // --- Loader quips: the hamster deserves commentary ---
    const QUIPS = [
        'Feeding the hamster…',
        'Wheel spinning at maximum RPM…',
        'Snatching pixels from the void…',
        'Negotiating with the server hamsters…',
        'Untangling the internet tubes…',
        'Compressing hamster sweat into video…',
        'Almost there, little guy is giving it everything…'
    ];
    let quipTimer, fadeTimer;
    function startQuips() {
        const el = byId('loaderQuip');
        let i = 0;
        el.textContent = QUIPS[0];
        quipTimer = setInterval(() => {
            el.classList.add('fade');
            fadeTimer = setTimeout(() => {
                i = (i + 1) % QUIPS.length;
                el.textContent = QUIPS[i];
                el.classList.remove('fade');
            }, 300);
        }, 2600);
    }
    function stopQuips() {
        clearInterval(quipTimer);
        clearTimeout(fadeTimer);
        byId('loaderQuip').classList.remove('fade');
    }

    function showNotice(message) {
        // Server messages and filenames are untrusted text, including in history.
        notice.textContent = message;
        notice.hidden = !message;
    }

    function updateInput() {
        input.rows = Math.min(input.value.split('\n').length, 5);
        const count = uniqueLinks(input.value).length;
        byId('submitText').textContent = count > 1 ? 'Snatch ' + count + ' links' : 'Snatch it';
    }

    function setLinks(text) {
        input.value = text;
        updateInput();
    }

    input.addEventListener('input', () => {
        updateInput();
        showNotice('');
    });
    input.addEventListener('keydown', event => {
        if (event.key === 'Enter' && !event.shiftKey && !event.isComposing) {
            event.preventDefault();
            form.requestSubmit();
        }
    });

    // Accept dragged links and plain text, never automatic submissions.
    const card = form.closest('.card');
    card.addEventListener('dragover', event => event.preventDefault());
    card.addEventListener('drop', event => {
        event.preventDefault();
        if (submit.disabled) return;
        const list = event.dataTransfer.getData('text/uri-list');
        const links = list ? list.split('\n').filter(line => !line.startsWith('#')).join('\n')
                           : event.dataTransfer.getData('text/plain');
        if (links.trim()) {
            setLinks([input.value.trim(), links.trim()].filter(Boolean).join('\n'));
            showNotice('');
            input.focus();
        }
    });
    paste.addEventListener('click', async () => {
        try {
            const text = await navigator.clipboard.readText();
            if (submit.disabled) return;
            setLinks(text.trim());
            showNotice('');
        } catch {
            showNotice('Clipboard access is unavailable. Paste the link directly into the field.');
        }
        input.focus();
    });

    byId('restoreLink').addEventListener('click', () => {
        if (!selected || submit.disabled) return;
        setLinks(uniqueLinks(input.value + '\n' + selected.source).join('\n'));
        input.focus();
    });

    stop.addEventListener('click', () => {
        queue.abort();
        stop.disabled = true;
        stop.textContent = 'Stopping after this file…';
    });

    let copyTimer;
    byId('copyLink').addEventListener('click', async () => {
        const item = selected;
        try {
            await navigator.clipboard.writeText(item.link);
            if (item !== selected) return;
            byId('copyLabel').textContent = 'Copied!';
            clearTimeout(copyTimer);
            copyTimer = setTimeout(() => { byId('copyLabel').textContent = 'Copy link'; }, 1800);
        } catch {
            if (item !== selected) return;
            const manual = byId('manualCopy');
            manual.hidden = false;
            manual.value = item.link;
            manual.select();
        }
    });

    function syncBusyLayout() {
        document.querySelector('.shell').classList.toggle('is-busy', !loading.hidden || !result.hidden || history.length > 0);
    }

    // Keep recent downloads in memory only, scoped to this tab and page load.
    function renderHistory() {
        const items = byId('historyItems');
        items.replaceChildren();
        for (const item of history) {
            if (item === selected) continue;
            const row = byId('historyItem').content.cloneNode(true);
            const select = row.querySelector('button');
            select.setAttribute('aria-label', 'Preview ' + item.name);
            select.title = 'Preview ' + item.name;
            select.addEventListener('click', () => showResult(item));
            row.querySelector('.history-name').textContent = item.name;
            row.querySelector('.history-time').textContent = item.time + (item.cached ? ' · Cached' : '');
            const link = row.querySelector('a');
            link.href = item.file;
            link.title = 'Download ' + item.name;
            link.setAttribute('aria-label', link.title);
            items.append(row);
        }
        byId('history').hidden = !items.childElementCount;
        syncBusyLayout();
    }

    byId('clearHistory').addEventListener('click', () => {
        history.length = 0;
        if (selected) history.push(selected);
        renderHistory();
        input.focus();
    });

    function clearResult() {
        // Stop buffering the previous preview when replacing it.
        const media = preview.firstElementChild;
        if (media) {
            media.removeAttribute('src');
            media.load();
            media.remove();
        }
        selected = undefined;
        result.hidden = true;
        byId('manualCopy').hidden = true;
        byId('manualCopy').value = '';
        byId('copyLabel').textContent = 'Copy link';
        byId('previewError').hidden = true;
    }

    function showResult(item) {
        clearResult();
        selected = item;
        byId('resultTitle').textContent = item.cached ? 'Ready from cache' : 'Snatched! 🎉';
        byId('fileName').textContent = item.name;
        byId('downloadFile').href = item.file;
        const media = document.createElement(item.audio ? 'audio' : 'video');
        media.setAttribute('aria-label', 'Preview ' + item.name);
        media.controls = true;
        media.playsInline = true;
        media.preload = 'metadata';
        media.addEventListener('error', () => {
            if (preview.contains(media)) byId('previewError').hidden = false;
        });
        media.src = item.file + '?stream=true';
        preview.append(media);
        result.hidden = false;
        renderHistory();
        byId('resultTitle').focus({ preventScroll: true });
        result.scrollIntoView({ block: 'nearest' });
    }

    function setBusy(busy) {
        input.readOnly = busy;
        byId('restoreLink').disabled = submit.disabled = paste.disabled = busy;
        form.setAttribute('aria-busy', String(busy));
        byId('busyLabel').hidden = loading.hidden = !busy;
        byId('idleLabel').hidden = busy;
        if (busy) {
            stop.textContent = 'Stop after this file';
            stop.disabled = false;
            clearResult();
            showNotice('');
            renderHistory();
            startQuips();
            startElapsed();
            loading.scrollIntoView({ block: 'nearest' });
        } else {
            stopQuips();
            stopElapsed();
            syncBusyLayout();
        }
    }

    async function download(url) {
        const response = await fetch(localUrl('download'), {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ url })
        });
        const data = await response.json().catch(() => null);
        if (!response.ok || !data?.success || !data.file_url) {
            throw new Error(data?.error || 'The download failed. Check the link and try again.');
        }
        const links = mediaLinks(data.file_url, location.href);
        return { ...links, cached: data.cached, source: url, time: new Date().toLocaleTimeString() };
    }

    form.addEventListener('submit', async event => {
        event.preventDefault();
        if (submit.disabled) return;
        let urls;
        try {
            urls = parseQueue(input.value);
        } catch (error) {
            const wrap = input.closest('.input-wrap');
            wrap.classList.add('shake');
            setTimeout(() => wrap.classList.remove('shake'), 450);
            showNotice(error.message);
            input.focus();
            return;
        }

        queue = new AbortController();
        setBusy(true);
        try {
            const { remaining, errors } = await runQueue(urls, async (url, index) => {
                stop.hidden = index + 1 === urls.length;
                byId('queueProgress').textContent = (index + 1) + ' of ' + urls.length + ' · ' + new URL(url).hostname;
                const item = await download(url);
                const duplicate = history.findIndex(previous => previous.file === item.file);
                if (duplicate >= 0) history.splice(duplicate, 1);
                history.unshift(item);
                if (history.length > MAX_LINKS) history.pop();
                renderHistory();
            }, queue.signal);
            setLinks(remaining.join('\n'));
            if (remaining.length && urls.length > 1) {
                errors.push('Unfinished links are in the field above. Submit again to retry.');
            }
            showNotice(errors.join('\n'));
            if (remaining.length < urls.length && !selected && history.length) showResult(history[0]);
            if (remaining.length) input.focus();
        } finally {
            setBusy(false);
        }
    });
}
