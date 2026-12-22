// Boot animation
const bootScreen = document.getElementById('boot');
const bootBarEl = document.getElementById('boot-bar');
const bootPctEl = document.getElementById('boot-pct');
const siteWrap = document.getElementById('site');

if (bootScreen && bootBarEl && bootPctEl && siteWrap) {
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

    // Skip the boot animation when returning from another document. This
    // applies to SPA and multi-page shells alike.
    const skipBoot =
        document.documentElement.classList.contains('ssg-skip-boot');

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

}

// Hash routing — routes come from generated sections.
const allViews = document.querySelectorAll('.view[id^="view-"]');

const validRoutes = Array.from(allViews, view =>
    view.id.slice('view-'.length)
);

const navItems = document.querySelectorAll('.nav a[data-route]');
let hasInternalRouteHistory = false;

if (allViews.length) {
    function showPage(routeName) {
        if (!validRoutes.includes(routeName)) {
            routeName = validRoutes.includes('home')
                ? 'home'
                : validRoutes[0];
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
        return validRoutes.includes(hash)
            ? hash
            : (validRoutes.includes('home') ? 'home' : validRoutes[0]);
    }

    window.addEventListener('hashchange', () => {
        hasInternalRouteHistory = true;
        showPage(getCurrentRoute());
    });

    showPage(getCurrentRoute());
}

// Shared Back link: SPA history first, standalone browser history otherwise.
document.addEventListener('click', event => {
    if (event.button !== 0 ||
        event.metaKey || event.ctrlKey ||
        event.shiftKey || event.altKey) return;

    const link = event.target instanceof Element
        ? event.target.closest('a[data-back]')
        : null;

    if (!link) return;

    if (allViews.length) {
        event.preventDefault();

        if (hasInternalRouteHistory) {
            history.back();
        } else {
            location.hash = validRoutes.includes('home')
                ? '#home'
                : '#' + validRoutes[0];
        }

        return;
    }

    let sameOriginReferrer = false;

    try {
        sameOriginReferrer =
            Boolean(document.referrer) &&
            new URL(document.referrer).origin === location.origin;
    } catch {}

    if (sameOriginReferrer && history.length > 1) {
        event.preventDefault();
        history.back();
    }
});

// Load manifests for home previews
async function loadHomeManifests() {
    const blogContainer = document.getElementById('home-blog-preview');
    const mediaContainer = document.getElementById('home-media-preview');

    if (blogContainer) {
        try {
            const res = await fetch('blogs/manifest.json', {
                cache: 'no-store'
            });

            if (!res.ok) throw new Error('no blog manifest');

            const items = await res.json();
            if (!Array.isArray(items)) throw new Error('invalid blog manifest');

            if (items.length === 0) {
                blogContainer.innerHTML =
                    '<div class="feed-item"><div class="feed-item-title">No entries yet.</div><div class="feed-item-meta">drop .txt files into blogs/</div></div>';
            } else {
                blogContainer.innerHTML = items.slice(0, 3).map(item => `
                    <div class="feed-item">
                        <div class="feed-item-title">${escapeHtml(item.title)}</div>
                        <div class="feed-item-meta">${formatDate(item.date)}</div>
                        <div class="feed-item-desc">${escapeHtml(item.excerpt)}</div>
                    </div>
                `).join('');
            }
        } catch {
            blogContainer.innerHTML =
                '<div class="feed-item"><div class="feed-item-title">Blog directory ready.</div><div class="feed-item-meta">drop .txt files into blogs/</div></div>';
        }
    }

    if (mediaContainer) {
        try {
            const res = await fetch('media/manifest.json', {
                cache: 'no-store'
            });

            if (!res.ok) throw new Error('no media manifest');

            const items = await res.json();
            if (!Array.isArray(items)) throw new Error('invalid media manifest');

            if (items.length === 0) {
                mediaContainer.innerHTML =
                    '<div class="feed-item media-card"><div class="feed-item-title">No media yet.</div><div class="feed-item-meta">drop .jpg / .png into media/</div></div>';
            } else {
                mediaContainer.innerHTML = items.slice(0, 8).map(item => `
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
        } catch {
            mediaContainer.innerHTML =
                '<div class="feed-item media-card"><div class="feed-item-title">Media directory ready.</div><div class="feed-item-meta">drop .jpg / .png files into media/</div></div>';
        }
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
