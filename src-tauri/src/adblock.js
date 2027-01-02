(function () {
    var blockedHosts = window.__CINESTREAM_BLOCKED_AD_HOSTS__ || [];
    var usesNativeRequestFilter = window.__CINESTREAM_NATIVE_REQUEST_FILTER__ === true;

    function getTauriInvoke() {
        return window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke;
    }

    function isBlockedUrl(value) {
        try {
            var url = new URL(typeof value === 'string' ? value : value.url, location.href);
            var host = url.hostname.toLowerCase();
            if (blockedHosts.some(function(domain) {
                return host === domain || host.endsWith('.' + domain);
            })) return true;
            var path = (url.pathname || '').toLowerCase();
            return path === '/af.js' || path.endsWith('/af.js') ||
                path.endsWith('/popunder.js') || path.endsWith('/popup.js');
        } catch (error) {
            return false;
        }
    }

    function isAppDataApi(value) {
        try {
            var url = new URL(typeof value === 'string' ? value : value.url, location.href);
            if (url.origin === 'https://api.themoviedb.org' ||
                url.origin === 'https://graphql.anilist.co' ||
                url.origin === 'https://api.jikan.moe') return true;
            var apiBase = window.CINESTREAM_CONFIG && window.CINESTREAM_CONFIG.apiBase;
            return !!apiBase && url.origin === new URL(apiBase).origin;
        } catch (error) {
            return false;
        }
    }

    function shouldBlock(value, requestType, method) {
        var url;
        try {
            url = new URL(typeof value === 'string' ? value : value.url, location.href).href;
        } catch (error) {
            return Promise.resolve(false);
        }

        var tauriInvoke = getTauriInvoke();
        if (typeof tauriInvoke !== 'function') return Promise.resolve(false);
        return tauriInvoke('should_block_request', {
            url: url,
            sourceUrl: location.href,
            requestType: requestType,
            method: method || 'GET'
        }).catch(function(error) {
            console.error('CineStream could not evaluate a network request:', error);
            return false;
        });
    }

    if (typeof window.fetch === 'function') {
        var fetch = window.fetch;
        window.fetch = function(input, init) {
            var context = this;
            if (isBlockedUrl(input)) return Promise.resolve(new Response(null, { status: 204 }));
            if (usesNativeRequestFilter || isAppDataApi(input)) return fetch.call(context, input, init);
            var method = (init && init.method) || (input && input.method) || 'GET';
            return shouldBlock(input, 'xmlhttprequest', method).then(function(blocked) {
                if (blocked) return new Response(null, { status: 204 });
                return fetch.call(context, input, init);
            });
        };
    }

    if (window.XMLHttpRequest) {
        var xhrOpen = XMLHttpRequest.prototype.open;
        var xhrSend = XMLHttpRequest.prototype.send;
        XMLHttpRequest.prototype.open = function(method, url) {
            this.__cinestreamRequest = {
                url: url,
                method: method,
                async: arguments.length < 3 || arguments[2] !== false
            };
            return xhrOpen.apply(this, arguments);
        };
        XMLHttpRequest.prototype.send = function() {
            var request = this.__cinestreamRequest;
            if (!request) return xhrSend.apply(this, arguments);

            if (isBlockedUrl(request.url)) {
                this.abort();
                return;
            }
            if (usesNativeRequestFilter || isAppDataApi(request.url)) {
                return xhrSend.apply(this, arguments);
            }

            if (!request.async) {
                return xhrSend.apply(this, arguments);
            }

            var xhr = this;
            var context = this;
            var sendArguments = arguments;
            return shouldBlock(request.url, 'xmlhttprequest', request.method).then(function(blocked) {
                if (blocked) {
                    xhr.abort();
                    return;
                }
                return xhrSend.apply(context, sendArguments);
            });
        };
    }

    // Ad scripts often retry with a redirect when window.open returns null, so hand
    // them a dead window object instead.
    function deadWindow() {
        var noop = function() {};
        return {
            closed: false, opener: null, close: noop, focus: noop, blur: noop, postMessage: noop,
            location: { href: 'about:blank', assign: noop, replace: noop, reload: noop },
            document: { open: noop, write: noop, writeln: noop, close: noop }
        };
    }

    function lockFunction(target, name, replacement) {
        try {
            Object.defineProperty(target, name, { value: replacement, writable: false, configurable: false });
        } catch (error) {
            target[name] = replacement;
        }
    }

    lockFunction(window, 'open', deadWindow);

    function opensElsewhere(element) {
        return !!element.target && element.target !== '_self';
    }

    // Links and forms that are not attached to the page never reach the listeners below.
    var anchorClick = HTMLAnchorElement.prototype.click;
    HTMLAnchorElement.prototype.click = function() {
        if (opensElsewhere(this) || isBlockedUrl(this.href)) return;
        return anchorClick.apply(this, arguments);
    };
    var formSubmit = HTMLFormElement.prototype.submit;
    HTMLFormElement.prototype.submit = function() {
        if (opensElsewhere(this)) return;
        return formSubmit.apply(this, arguments);
    };

    // Dialog boxes raised from inside an embed are ad pop-ups.
    if (window.top !== window) {
        window.alert = function() {};
        window.confirm = function() { return false; };
        window.prompt = function() { return null; };

        // Android TV remotes send Enter/DPAD_CENTER (and media keys) rather
        // than Spacebar, so embed players ignore OK when trying to play/pause
        // or unmute. Handle them directly inside the player frame.
        function toggleEmbedVideo(forceAction) {
            var video = document.querySelector('video');
            if (!video) return false;
            var shouldPlay = forceAction === 'play' ? true
                : forceAction === 'pause' ? false
                : video.paused;
            if (shouldPlay) {
                if (video.muted) video.muted = false;
                var playPromise = video.play();
                if (playPromise && typeof playPromise.catch === 'function') {
                    playPromise.catch(function() {
                        video.play().catch(function() {});
                    });
                }
            } else {
                video.pause();
            }
            return true;
        }

        function isInteractiveTarget(el) {
            if (!el || el.nodeType !== 1) return false;
            var tag = el.tagName;
            if (tag === 'BUTTON' || tag === 'A' || tag === 'INPUT' ||
                tag === 'SELECT' || tag === 'TEXTAREA') return true;
            var role = el.getAttribute && el.getAttribute('role');
            return role === 'button' || role === 'link' || role === 'menuitem' || role === 'option';
        }

        document.addEventListener('keydown', function(event) {
            if (event.shiftKey || event.ctrlKey || event.altKey || event.metaKey) return;
            var key = event.key;
            var code = event.keyCode;
            var action = null;

            if (key === 'MediaPlayPause') action = 'toggle';
            else if (key === 'MediaPlay') action = 'play';
            else if (key === 'MediaPause') action = 'pause';
            else if ((key === 'Enter' || code === 13 || code === 23) &&
                     !isInteractiveTarget(document.activeElement)) {
                action = 'toggle';
            }

            if (action && toggleEmbedVideo(action)) {
                event.preventDefault();
                event.stopImmediatePropagation();
            }
        }, true);
    }

    document.addEventListener('click', function(event) {
        var target = event.target;
        var link = target && target.closest ? target.closest('a[href]') : null;
        if (link && (isBlockedUrl(link.href) || (link.target && link.target !== '_self'))) {
            event.preventDefault();
            event.stopImmediatePropagation();
        }
    }, true);

    document.addEventListener('submit', function(event) {
        var form = event.target;
        if (form && form.target && form.target !== '_self') {
            event.preventDefault();
            event.stopImmediatePropagation();
        }
    }, true);

    function removeBlockedResources(root) {
        if (!root || root.nodeType !== 1) return;
        if (root.matches('[src]') && isBlockedUrl(root.src)) root.remove();
        root.querySelectorAll('[src]').forEach(function(element) {
            if (isBlockedUrl(element.src)) element.remove();
        });
    }

    // Inside embedded players (e.g. Server 2 / vidsrc.to), neutralize known ad
    // containers and invisible full-screen click-hijack overlays.
    var AD_SELECTOR = [
        'ins.adsbygoogle',
        '[id^="div-gpt-ad"]',
        '[id*="ad-overlay" i]',
        '[class*="ad-overlay" i]',
        '[id*="popunder" i]',
        '[class*="popunder" i]',
        '[class*="ad-banner" i]',
        '[id*="ad-banner" i]',
        'iframe[src*="doubleclick"]',
        'iframe[src*="googlesyndication"]',
        'iframe[src*="popads"]',
        'iframe[src*="exoclick"]',
        'iframe[src*="adsterra"]',
        'iframe[src*="acscdn"]',
        'iframe[src*="monetag"]'
    ].join(',');

    function stripEmbedAds() {
        if (window.top === window || !document.body) return;
        try {
            document.querySelectorAll(AD_SELECTOR).forEach(function(el) {
                el.remove();
            });
            var vw = window.innerWidth || document.documentElement.clientWidth || 0;
            var vh = window.innerHeight || document.documentElement.clientHeight || 0;
            if (vw < 100 || vh < 100) return;

            // Remove invisible full-screen click-capture overlays (<a> or empty <div>)
            var candidates = document.querySelectorAll('a[target="_blank"], body > div, body > a');
            candidates.forEach(function(el) {
                if (el.tagName !== 'A' && el.tagName !== 'DIV') return;
                if (el.querySelector && el.querySelector('video, iframe, button, input, select, [role="button"]')) return;
                var style = window.getComputedStyle(el);
                if (style.position !== 'fixed' && style.position !== 'absolute') return;
                var z = parseInt(style.zIndex, 10) || 0;
                if (z < 999) return;
                var rect = el.getBoundingClientRect();
                if (rect.width < vw * 0.75 || rect.height < vh * 0.75) return;
                var bg = style.backgroundColor || '';
                var transparent = style.opacity === '0' || bg === 'transparent' || bg === 'rgba(0, 0, 0, 0)';
                var hasText = (el.textContent || '').trim().length > 0;
                if (transparent && (!hasText || el.tagName === 'A')) {
                    el.remove();
                }
            });
        } catch (error) {}
    }

    new MutationObserver(function(records) {
        records.forEach(function(record) {
            record.addedNodes.forEach(removeBlockedResources);
        });
        if (window.top !== window) stripEmbedAds();
    }).observe(document, { childList: true, subtree: true });

    if (window.top !== window) {
        setInterval(stripEmbedAds, 1500);
        if (document.readyState === 'loading') {
            document.addEventListener('DOMContentLoaded', stripEmbedAds);
        } else {
            stripEmbedAds();
        }
    }
})();


