// Boot animation
const bootScreen = document.getElementById('boot');
const bootBarEl = document.getElementById('boot-bar');
const bootPctEl = document.getElementById('boot-pct');
const siteWrap = document.getElementById('site');
const routingMode = document.body.dataset.routing;

const prefersReducedMotion =
    window.matchMedia('(prefers-reduced-motion: reduce)').matches;

const cellCount = 28;
let booted = false;

function finishBoot() {
    if (booted) return;
    booted = true;

    bootScreen.classList.add('done');
    siteWrap.classList.add('ready');

    setTimeout(() => {
        bootScreen.style.display = 'none';
    }, 480);
}

// Multi-page: skip the animation after the first page in this tab.
let skipBoot = false;

if (routingMode === 'multi') {
    skipBoot =
        document.documentElement.classList.contains('ssg-skip-boot');
}

if (skipBoot) {
    bootScreen.style.display = 'none';
    siteWrap.classList.add('ready');
    booted = true;
} else {
    for (let i = 0; i < cellCount; i++) {
        const cell = document.createElement('div');
        cell.className = 'boot-bar-cell';
        bootBarEl.appendChild(cell);
    }

    const barCells = bootBarEl.querySelectorAll('.boot-bar-cell');

    if (prefersReducedMotion) {
        setTimeout(finishBoot, 150);
    } else {
        let currentPct = 0;

        function drawBar() {
            const filled = Math.round((currentPct / 100) * cellCount);

            barCells.forEach((cell, idx) => {
                cell.classList.toggle('on', idx < filled);
            });

            bootPctEl.textContent = currentPct + '%';
        }

        const startTime = performance.now();
        const bootDuration = 1500;

        function tick(now) {
            if (booted) return;

            const elapsed = now - startTime;
            const progress = Math.min(elapsed / bootDuration, 1);
            const eased = 1 - Math.pow(1 - progress, 2.2);

            currentPct = Math.round(eased * 100);
            drawBar();

            if (progress < 1) {
                requestAnimationFrame(tick);
            } else {
                currentPct = 100;
                drawBar();
                setTimeout(finishBoot, 300);
            }
        }

        requestAnimationFrame(tick);
    }
}

// Hash routing — routes come from generated sections.
const allViews = document.querySelectorAll('.view[id^="view-"]');

const validRoutes = Array.from(allViews, view =>
    view.id.slice('view-'.length)
);

const navItems = document.querySelectorAll('.nav a[data-route]');

function showPage(routeName) {
    if (!validRoutes.includes(routeName)) {
        routeName = validRoutes.includes('home') ? 'home' : validRoutes[0];
    }

    allViews.forEach(view => {
        view.classList.toggle(
            'active',
            view.id === 'view-' + routeName
        );
    });

    navItems.forEach(link => {
        link.classList.toggle(
            'active',
            link.dataset.route === routeName
        );
    });

    window.scrollTo({ top: 0, behavior: 'smooth' });
}

function getCurrentRoute() {
    const hash = window.location.hash.slice(1).toLowerCase();
    return validRoutes.includes(hash) ? hash : 'home';
}

window.addEventListener('hashchange', () => {
    showPage(getCurrentRoute());
});

showPage(getCurrentRoute());

// Load manifests for home previews
async function loadHomeManifests() {
    // Blog preview
    try {
        const res = await fetch('blogs/manifest.json', {
            cache: 'no-store'
        });

        if (res.ok) {
            const items = await res.json();
            const container = document.getElementById('home-blog-preview');

            if (items.length === 0) {
                container.innerHTML =
                    '<div class="feed-item"><div class="feed-item-title">No entries yet.</div><div class="feed-item-meta">drop .txt files into blogs/</div></div>';
            } else {
                container.innerHTML = items.slice(0, 3).map(item => `
                    <div class="feed-item">
                        <div class="feed-item-title">${escapeHtml(item.title)}</div>
                        <div class="feed-item-meta">${formatDate(item.date)}</div>
                        <div class="feed-item-desc">${escapeHtml(item.excerpt)}</div>
                    </div>
                `).join('');
            }
        } else {
            throw new Error('no manifest');
        }
    } catch {
        document.getElementById('home-blog-preview').innerHTML =
            '<div class="feed-item"><div class="feed-item-title">Blog directory ready.</div><div class="feed-item-meta">drop .txt files into blogs/</div></div>';
    }

    // Media preview
    try {
        const res = await fetch('media/manifest.json', {
            cache: 'no-store'
        });

        if (res.ok) {
            const items = await res.json();
            const container = document.getElementById('home-media-preview');

            if (items.length === 0) {
                container.innerHTML =
                    '<div class="feed-item media-card"><div class="feed-item-title">No media yet.</div><div class="feed-item-meta">drop .jpg / .png into media/</div></div>';
            } else {
                container.innerHTML = items.slice(0, 8).map(item => `
                    <div class="feed-item media-card">
                        <div class="feed-thumb">
                            ${item.type === 'video'
                                ? '<span style="color:var(--text-faint);font-size:11px;">▶ video</span>'
                                : `<img src="media/${encodeURIComponent(item.file)}" alt="${escapeHtml(item.title)}" loading="lazy">`}
                        </div>
                        <div class="feed-item-title">${escapeHtml(item.title)}</div>
                        <div class="feed-item-meta">${formatDate(item.date)}</div>
                    </div>
                `).join('');
            }
        } else {
            throw new Error('no manifest');
        }
    } catch {
        document.getElementById('home-media-preview').innerHTML =
            '<div class="feed-item media-card"><div class="feed-item-title">Media directory ready.</div><div class="feed-item-meta">drop .jpg / .png into media/</div></div>';
    }
}

function formatDate(iso) {
    if (!iso) return '';

    const d = new Date(iso);
    if (isNaN(d)) return iso;

    return d.toISOString().slice(0, 10);
}

function escapeHtml(str) {
    return String(str)
        .replace(/&/g, '&amp;')
        .replace(/</g, '&lt;')
        .replace(/>/g, '&gt;')
        .replace(/"/g, '&quot;');
}

loadHomeManifests();
