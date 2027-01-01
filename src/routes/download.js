// Resolve the UI and its API under the same prefix, including proxy mounts.
function localUrl(path, page = location.href) {
    const base = new URL(page);
    if (!base.pathname.endsWith('/')) base.pathname += '/';
    return new URL(path, base);
}

// Only the sign-in request carries a credential. Files and subsequent downloads
// use the server's HttpOnly cookie, including native media range requests.
export function sessionRequest(page, method = 'GET', token) {
    return new Request(localUrl('session', page), {
        method,
        mode: 'same-origin',
        redirect: 'error',
        cache: 'no-store',
        headers: method === 'POST' ? { Authorization: 'Bearer ' + token } : {}
    });
}

// A cancelled download needn't wait for the next polling interval.
function delay(ms, signal) {
    return new Promise(resolve => {
        const timer = setTimeout(done, ms);
        function done() {
            clearTimeout(timer);
            signal.removeEventListener('abort', done);
            resolve();
        }
        if (signal.aborted) done();
        else signal.addEventListener('abort', done);
    });
}

// Older servers return the result immediately. Only an accepted job may be
// polled, and only that GET is safe to retry after a network interruption.
export function startDownload(page, url, send = fetch, wait = delay, onAccepted = () => {}) {
    const controller = new AbortController();
    const options = { mode: 'same-origin', redirect: 'error', cache: 'no-store', signal: controller.signal };
    let job;
    let cancellation;

    function checkActive() {
        if (controller.signal.aborted) throw new DOMException('Cancelled', 'AbortError');
    }

    async function run() {
        const response = await send(localUrl('download', page), {
            ...options,
            method: 'POST',
            headers: { 'Content-Type': 'application/json', Prefer: 'respond-async' },
            body: JSON.stringify({ url })
        });
        checkActive();
        if (response.status !== 202) return response;
        const pending = await response.json().catch(() => null);
        checkActive();
        const uuid = /^[\da-f]{8}(?:-[\da-f]{4}){3}-[\da-f]{12}$/i;
        if (pending?.status !== 'running' || typeof pending.job_id !== 'string' || !uuid.test(pending.job_id)) {
            throw new Error('The server returned an invalid download job.');
        }
        // Never follow a supplied Location header or expose the source URL in a poll.
        job = localUrl('jobs/' + pending.job_id, page);
        onAccepted();
        let interval = 150;
        let failures = 0;
        while (true) {
            await wait(interval, controller.signal);
            interval = 1200;
            checkActive();
            try {
                const poll = await send(job, options);
                checkActive();
                if (poll.status >= 500 && ++failures <= 3) continue;
                if (poll.status !== 202) return poll;
                const status = await poll.json();
                if (status.status !== 'running' || status.job_id !== pending.job_id) {
                    throw new Error('The server returned an invalid job status.');
                }
                failures = 0;
            } catch (error) {
                if (controller.signal.aborted || ++failures > 3) throw error;
            }
        }
    }

    async function removeJob() {
        // Give cancellation a short chance before revoking the session cookie.
        const timeout = new AbortController();
        const timer = setTimeout(() => timeout.abort(), 1500);
        try {
            const response = await send(job, { ...options, method: 'DELETE', signal: timeout.signal });
            return response.status === 204;
        } catch {
            // Signing out must still work if the job is already gone or unreachable.
            return false;
        } finally {
            clearTimeout(timer);
        }
    }
    function cancel() {
        controller.abort();
        // Cancel and sign out can overlap. Both should wait on the same DELETE.
        if (job) cancellation ??= removeJob();
        return cancellation;
    }
    return { result: run().finally(() => { job = undefined; }), cancel };
}

export function isValidVideoUrl(url) {
    if (!/^https?:\/\/[^/]/i.test(url) || /[\s\\\x00-\x1f\x7f]/.test(url)) return false;
    try {
        const u = new URL(url);
        return Boolean(u.hostname) && !u.username && !u.password && u.port !== '0';
    } catch {
        return false;
    }
}

const MAX_LINKS = 10;

function linkLines(text) {
    const lines = text.split(/\r\n?|\n/).map(line => line.trim());
    return lines.filter(Boolean);
}

function uniqueLinks(text) {
    return [...new Set(linkLines(text))];
}

export function queueSummary(text, touch = false) {
    const lines = linkLines(text);
    const count = new Set(lines).size;
    const duplicates = lines.length - count;
    const excess = count - MAX_LINKS;
    let tip = 'Up to 10 links, one per line';
    if (excess > 0) tip = 'Remove ' + excess + (excess === 1 ? ' link' : ' links') + ' to continue';
    else if (duplicates) tip = duplicates + (duplicates === 1 ? ' duplicate' : ' duplicates') + ' skipped';
    else if (count && count < MAX_LINKS) tip = touch ? 'Paste again to add a link' : 'Shift + Enter adds a new line';
    return { count, tip, overLimit: excess > 0 };
}

export function parseQueue(text) {
    const urls = uniqueLinks(text);
    if (urls.length > MAX_LINKS) throw new Error('Submit up to 10 links at a time.');
    if (!urls.length) throw new Error('Paste a video or audio link to get started.');
    const invalid = urls.find(url => !isValidVideoUrl(url));
    if (invalid) {
        const index = text.split(/\r\n?|\n/).findIndex(line => line.trim() === invalid);
        throw new Error('Check line ' + (index + 1) + '. Use an HTTP or HTTPS link without credentials.');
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
            if (signal.aborted && error.name === 'AbortError') continue;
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

// Metadata comes from the existing local preview, without an extra file request.
export function mediaInfo(item, media) {
    const parts = [item.audio ? 'Audio' : 'Video', new URL(item.source).hostname];
    if (!item.audio && media?.videoWidth && media.videoHeight) {
        parts.push(media.videoWidth + ' × ' + media.videoHeight);
    }
    if (Number.isFinite(media?.duration) && media.duration > 0) {
        const seconds = Math.round(media.duration);
        const hours = Math.floor(seconds / 3600);
        const minutes = Math.floor(seconds / 60) % 60;
        const pad = n => String(n).padStart(2, '0');
        parts.push((hours ? hours + ':' + pad(minutes) : minutes) + ':' + pad(seconds % 60));
    }
    return parts.join(' · ');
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
    const cancel = byId('cancelNow');
    const steps = byId('queueSteps');
    const login = byId('signInForm');
    const token = byId('token');
    const signOut = byId('signOut');
    const workspace = byId('workspace');
    const touch = matchMedia('(pointer: coarse)');
    let selected;
    let queue;
    let activeRequest;
    let cancelling;

    function updateSession({ required, authenticated }) {
        signOut.hidden = !required || !authenticated;
        login.hidden = !required || authenticated;
        workspace.hidden = !login.hidden;
        if (!login.hidden) {
            byId('insecure').hidden = window.isSecureContext;
            if (!touch.matches) token.focus();
        }
    }

    async function sessionStatus() {
        const response = await fetch(sessionRequest(location.href));
        if (!response.ok) throw new Error('Unable to read session.');
        return response.json();
    }

    // A temporary status failure must not block a public server. A 401 from
    // /download also prompts for a new session, preserving the pending links.
    async function refreshSession() {
        try {
            const status = await sessionStatus();
            if (login.hidden && !signOut.disabled && !submit.disabled) updateSession(status);
        } catch {
            // /download will enforce the session even if the status check failed.
        }
    }
    // Avoid opening the on-screen keyboard before a touch user taps the field.
    if (!touch.matches && document.activeElement === document.body) input.focus({ preventScroll: true });
    refreshSession();
    window.addEventListener('pageshow', event => {
        if (event.persisted) refreshSession();
    });

    login.addEventListener('submit', async event => {
        event.preventDefault();
        const button = byId('signIn');
        if (button.disabled) return;
        const error = byId('sessionError');
        token.readOnly = true;
        button.disabled = true;
        error.hidden = true;
        try {
            const request = sessionRequest(location.href, 'POST', token.value.trim());
            token.value = '';
            const response = await fetch(request);
            if (response.status === 401) {
                error.textContent = 'Invalid token. Check it and try again.';
                error.hidden = false;
                token.focus();
                return;
            }
            if (response.status !== 204) throw new Error('Unable to sign in.');
            const status = await sessionStatus();
            updateSession(status);
            if (!login.hidden) {
                error.textContent = 'Session unavailable. Allow site cookies and check the server URL.';
                error.hidden = false;
                return;
            }
            if (selected && !byId('previewError').hidden) showResult(selected);
            else input.focus();
        } catch {
            error.textContent = 'Could not sign in. Check your connection and try again.';
            error.hidden = false;
            token.focus();
        } finally {
            token.value = '';
            token.readOnly = false;
            button.disabled = false;
        }
    });

    signOut.addEventListener('click', async () => {
        signOut.disabled = true;
        queue?.abort();
        await activeRequest?.cancel();
        try {
            const response = await fetch(sessionRequest(location.href, 'DELETE'));
            if (!response.ok) throw new Error('Unable to sign out.');
            queue = undefined;
            activeRequest = cancelling = undefined;
            setBusy(false);
            clearResult();
            setLinks('');
            history.length = 0;
            renderHistory();
            showNotice('');
            updateSession({ required: true, authenticated: false });
        } catch {
            showNotice('Could not sign out. Check your connection and try again.');
        } finally {
            signOut.disabled = false;
        }
    });

    // Check on return to the tab instead of polling a hidden page.
    let checking = false;
    async function checkHealth() {
        if (checking || (document.hidden && byId('statusPill').dataset.state !== 'checking')) return;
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

    const guide = byId('helpDialog');
    byId('helpBtn').addEventListener('click', () => guide.showModal());
    byId('closeHelp').addEventListener('click', () => guide.close());
    guide.addEventListener('click', event => {
        if (event.target !== guide) return;
        const rect = guide.getBoundingClientRect();
        if (event.clientX < rect.left || event.clientX > rect.right ||
            event.clientY < rect.top || event.clientY > rect.bottom) guide.close();
    });

    // Neither shortcut should consume characters in a link or a token.
    document.addEventListener('keydown', event => {
        if (event.defaultPrevented || event.isComposing || event.metaKey || event.ctrlKey || event.altKey
            || guide.open || event.target.matches('input, textarea, [contenteditable]')) return;
        if (event.key === '?') {
            event.preventDefault();
            guide.showModal();
        } else if (event.key === '/') {
            event.preventDefault();
            if (!login.hidden) token.focus();
            else if (!loading.hidden) byId('loaderTitle').focus();
            else input.focus();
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

    function showNotice(message, info = false) {
        // Server messages and filenames are untrusted text, including in history.
        notice.classList.toggle('info', info);
        notice.textContent = message;
        notice.hidden = !message;
    }

    function updateInput() {
        input.rows = Math.min(input.value.split('\n').length, 5);
        const { count, tip, overLimit } = queueSummary(input.value, touch.matches);
        byId('linkCount').textContent = count + ' / ' + MAX_LINKS;
        if (byId('queueTip').textContent !== tip) byId('queueTip').textContent = tip;
        form.classList.toggle('over-limit', overLimit);
        byId('clearLinks').hidden = !input.value;
        byId('pasteLabel').textContent = count ? 'Add link' : 'Paste';
        paste.title = count ? 'Add links from clipboard' : 'Paste from clipboard';
        paste.setAttribute('aria-label', paste.title);
        byId('submitText').textContent = count > 1 && !overLimit ? 'Snatch ' + count + ' links' : 'Snatch it';
    }
    updateInput();

    function setLinks(text) {
        input.value = text;
        input.scrollLeft = 0;
        updateInput();
    }

    byId('clearLinks').addEventListener('click', () => {
        setLinks('');
        showNotice('');
        input.focus();
    });

    input.addEventListener('input', () => {
        input.closest('.input-wrap').classList.remove('shake');
        updateInput();
        showNotice('');
    });
    input.addEventListener('keydown', event => {
        if (event.key === 'Enter' && !event.shiftKey && !event.isComposing) {
            event.preventDefault();
            form.requestSubmit();
        }
    });

    function appendLinks(links) {
        if (!links.trim()) return;
        setLinks([input.value.trim(), links.trim()].filter(Boolean).join('\n'));
        input.scrollTop = input.scrollHeight;
        showNotice('');
        input.focus();
    }

    // Accept dragged links and plain text, never automatic submissions.
    const card = form.closest('.card');
    card.addEventListener('dragover', event => {
        event.preventDefault();
        if (!submit.disabled && !workspace.hidden) card.classList.add('is-dragging');
    });
    card.addEventListener('dragleave', event => {
        if (!card.contains(event.relatedTarget)) card.classList.remove('is-dragging');
    });
    card.addEventListener('drop', event => {
        event.preventDefault();
        card.classList.remove('is-dragging');
        if (submit.disabled || workspace.hidden) return;
        const list = event.dataTransfer.getData('text/uri-list');
        const links = list ? list.split('\n').filter(line => !line.startsWith('#')).join('\n')
                           : event.dataTransfer.getData('text/plain');
        appendLinks(links);
    });
    paste.addEventListener('click', async () => {
        try {
            const text = await navigator.clipboard.readText();
            if (submit.disabled || workspace.hidden) return;
            if (text.trim()) appendLinks(text);
            else showNotice('The clipboard is empty. Copy a link and try again.');
        } catch {
            if (submit.disabled || workspace.hidden) return;
            showNotice('Clipboard access is unavailable. Paste the link directly into the field.');
            input.focus();
        }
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

    cancel.addEventListener('click', () => {
        if (!activeRequest || cancel.disabled || cancel.hidden) return;
        stop.disabled = cancel.disabled = true;
        cancel.textContent = 'Cancelling…';
        queue.abort();
        cancelling = activeRequest.cancel();
    });

    // Only show hostnames. Link paths and query strings can contain private data.
    function prepareSteps(urls) {
        steps.replaceChildren();
        steps.hidden = urls.length === 1;
        if (steps.hidden) return;
        urls.forEach((url, index) => {
            const row = document.createElement('li');
            const name = document.createElement('span');
            const status = document.createElement('span');
            name.textContent = (index + 1) + '. ' + new URL(url).hostname;
            status.textContent = 'Waiting';
            row.append(name, status);
            steps.append(row);
        });
    }

    function markStep(index, state, label) {
        const row = steps.children[index];
        if (!row) return;
        row.dataset.state = state;
        if (state === 'running') row.setAttribute('aria-current', 'step');
        else row.removeAttribute('aria-current');
        row.lastElementChild.textContent = label;
    }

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
            const details = new URL(item.source).hostname + ' · ' + item.time + (item.cached ? ' · Cached' : '');
            select.classList.toggle('audio', item.audio);
            select.title = 'Preview ' + item.name;
            select.setAttribute('aria-label', select.title + ' · ' + details);
            select.addEventListener('click', () => showResult(item));
            row.querySelector('.history-name').textContent = item.name;
            row.querySelector('.history-time').textContent = details;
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
        renderHistory();
        input.focus();
    });

    byId('dismiss').addEventListener('click', () => {
        const index = history.indexOf(selected);
        if (index >= 0) history.splice(index, 1);
        clearResult();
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
        clearTimeout(copyTimer);
        selected = undefined;
        result.hidden = true;
        byId('mediaInfo').textContent = '';
        byId('fileName').textContent = '';
        byId('downloadFile').removeAttribute('href');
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
        byId('mediaInfo').textContent = mediaInfo(item);
        byId('downloadFile').href = item.file;
        const media = document.createElement(item.audio ? 'audio' : 'video');
        media.setAttribute('aria-label', 'Preview ' + item.name);
        media.controls = true;
        media.playsInline = true;
        media.preload = 'metadata';
        media.addEventListener('loadedmetadata', () => {
            if (preview.contains(media)) byId('mediaInfo').textContent = mediaInfo(item, media);
        });
        media.addEventListener('error', () => {
            if (!preview.contains(media)) return;
            media.hidden = true;
            byId('previewError').hidden = false;
            if (!signOut.hidden) refreshSession();
        });
        media.src = item.file + '?stream=true';
        preview.append(media);
        result.hidden = false;
        renderHistory();
        byId('resultTitle').focus({ preventScroll: true });
        result.scrollIntoView({ block: result.offsetHeight + 40 > innerHeight ? 'start' : 'nearest' });
    }

    function setBusy(busy) {
        input.readOnly = busy;
        byId('clearLinks').disabled = byId('restoreLink').disabled = submit.disabled = paste.disabled = busy;
        form.setAttribute('aria-busy', String(busy));
        document.querySelector('.shell').classList.toggle('is-running', busy);
        form.hidden = busy;
        loading.hidden = !busy;
        cancel.hidden = true;
        if (busy) {
            cancelling = undefined;
            stop.textContent = 'Stop after this file';
            cancel.textContent = 'Cancel now';
            stop.disabled = cancel.disabled = false;
            clearResult();
            showNotice('');
            renderHistory();
            startQuips();
            startElapsed();
            byId('loaderTitle').focus({ preventScroll: true });
            loading.scrollIntoView({ block: 'nearest' });
        } else {
            steps.replaceChildren();
            byId('queueProgress').textContent = '';
            stopQuips();
            stopElapsed();
            syncBusyLayout();
        }
    }

    async function download(url, current) {
        // Synchronous servers don't expose a job to cancel.
        activeRequest = startDownload(location.href, url, fetch, delay, () => {
            if (queue === current) cancel.hidden = false;
        });
        const response = await activeRequest.result.finally(() => {
            if (queue === current && !cancelling) cancel.hidden = true;
        });
        if (queue !== current) throw new DOMException('Cancelled', 'AbortError');
        if (response.status === 401) {
            current.abort();
            updateSession({ required: true, authenticated: false });
            throw new Error('Submit your link again to resume.');
        }
        // Avoid sending the rest of the queue into an overloaded server.
        if (response.status === 429 || response.status === 503) current.abort();
        const data = await response.json().catch(() => null);
        if (!response.ok || !data?.success || !data.file_url) {
            const error = data?.error || 'The download failed. Check the link and try again.';
            const job = data?.job_id && ['download_failed', 'timeout'].includes(data.code);
            throw new Error(job ? error + ' Job ID ' + data.job_id : error);
        }
        const links = mediaLinks(data.file_url, location.href);
        return { ...links, cached: data.cached, source: url, time: new Date().toLocaleTimeString() };
    }

    form.addEventListener('submit', async event => {
        event.preventDefault();
        if (submit.disabled || workspace.hidden || signOut.disabled) return;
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

        const current = new AbortController();
        queue = current;
        prepareSteps(urls);
        setBusy(true);
        let summary;
        let cancellation;
        try {
            summary = await runQueue(urls, async (url, index) => {
                stop.hidden = index + 1 === urls.length;
                byId('queueProgress').textContent = (index + 1) + ' of ' + urls.length + ' · ' + new URL(url).hostname;
                markStep(index, 'running', 'Downloading');
                let item;
                try {
                    item = await download(url, current);
                    if (current !== queue) return;
                    markStep(index, 'done', 'Ready');
                } catch (error) {
                    if (current === queue && !cancelling) markStep(index, 'failed', 'Failed');
                    throw error;
                }
                const duplicate = history.findIndex(previous => previous.file === item.file);
                if (duplicate >= 0) history.splice(duplicate, 1);
                history.unshift(item);
                if (history.length > MAX_LINKS) history.pop();
                renderHistory();
            }, current.signal);
            if (current === queue && cancelling) cancellation = await cancelling;
        } finally {
            if (current === queue) {
                activeRequest = cancelling = undefined;
                setBusy(false);
            }
        }
        if (current !== queue) return;
        queue = undefined;
        const { remaining, errors } = summary;
        setLinks(remaining.join('\n'));
        if (cancellation === false) errors.push('Stopped waiting. The server may still finish the current file.');
        const stopped = remaining.length > 0 && current.signal.aborted && !errors.length;
        if (stopped) {
            errors.push(cancellation ? 'Download cancelled. Unfinished links are ready to retry.'
                                     : 'Queue stopped. Unfinished links are ready to retry.');
        } else if (remaining.length && urls.length > 1) {
            errors.push('Unfinished links are in the field above. Submit again to retry.');
        }
        showNotice(errors.join('\n'), stopped);
        if (!workspace.hidden) {
            if (remaining.length < urls.length && !selected && history.length) showResult(history[0]);
            if (remaining.length) input.focus();
        }
    });
}
