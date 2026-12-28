(function () {
  'use strict';

  var BTN_ID = 'rf-admin-rail-btn';
  var GUEST_BTN_ID = 'rf-guest-rail-btn';
  var STAGE_ID = 'rf-admin-stage';
  var API_BASE = 'http://' + (window.location.hostname || 'localhost') + ':8005';
  var GUEST_TABS = ['people', 'locations', 'documents', 'test'];

  // Optional API key header forwarding when ARKIB_API_KEY is enabled on the backend
  function arkibAuthHeaders(extra) {
    var hdrs = Object.assign({}, extra || {});
    try {
      var k = (typeof window.ARKIB_API_KEY === 'string' && window.ARKIB_API_KEY.trim())
        || (localStorage.getItem('arkib_api_key') || '').trim();
      if (k) hdrs['x-arkib-api-key'] = k;
    } catch (_) {}
    return hdrs;
  }

  // Centralized LibreChat DOM selectors for resilience across LibreChat UI upgrades
  var DOM_SELECTORS = {
    markdownMessage: '.agent-turn .markdown.prose.message-content, .markdown.prose.message-content, .markdown.prose, [data-testid="message-content"] .markdown',
    reviewTableCandidates: '.agent-turn .markdown.prose.message-content table, .markdown.prose.message-content table, .markdown.prose table',
    reviewSlot: '[data-arkib-unk-slot]',
    unkBadge: '.arkib-unk-badge',
    verifiedBadge: '.arkib-verified-badge',
    jawiReviewInput: '[data-jawi-review-input="1"]',
    composerForm: 'form',
    composerTextarea: 'textarea, [contenteditable="true"]',
    sendButton: 'button[data-testid="send-button"], button[aria-label*="Send" i]'
  };

  // Server-backed HITL Jawi feedback cache hydrated from GET /v1/jawi-feedback?status=all
  var SERVER_JAWI_FEEDBACK = {};
  var SERVER_JAWI_HYDRATED = false;
  var SERVER_JAWI_HYDRATING = false;
  function hydrateJawiFeedbackFromServer(onDone) {
    if (SERVER_JAWI_HYDRATING) return;
    SERVER_JAWI_HYDRATING = true;
    try {
      fetch(API_BASE + '/v1/jawi-feedback?status=all', { headers: arkibAuthHeaders() })
        .then(function (r) { return r && r.ok ? r.json() : null; })
        .then(function (data) {
          if (data && Array.isArray(data.corrections)) {
            var nextMap = {};
            for (var i = 0; i < data.corrections.length; i++) {
              var it = data.corrections[i];
              var key = (it.raw_ocr || it.jawi || '').trim();
              if (!key) continue;
              nextMap[key] = {
                id: it.id,
                jawi: it.jawi || '',
                rumi: it.rumi || '',
                status: it.status || 'staged',
                confirmations: it.confirmations || 1
              };
            }
            SERVER_JAWI_FEEDBACK = nextMap;
            SERVER_JAWI_HYDRATED = true;
            if (window.__arkibShared) {
              window.__arkibShared.serverJawiFeedback = SERVER_JAWI_FEEDBACK;
              window.__arkibShared.serverJawiHydrated = true;
            }
            try {
              localStorage.setItem('arkib_jawi_verified_v1', JSON.stringify(nextMap));
            } catch (_) {}
            if (typeof onDone === 'function') onDone(nextMap);
          }
        })
        .catch(function () {})
        .finally(function () { SERVER_JAWI_HYDRATING = false; });
    } catch (_) {
      SERVER_JAWI_HYDRATING = false;
    }
  }

  // Expose shared runtime primitives across all IIFEs in admin-embed.js
  window.__arkibShared = {
    API_BASE: API_BASE,
    arkibAuthHeaders: arkibAuthHeaders,
    DOM_SELECTORS: DOM_SELECTORS,
    serverJawiFeedback: SERVER_JAWI_FEEDBACK,
    serverJawiHydrated: SERVER_JAWI_HYDRATED,
    hydrateJawiFeedbackFromServer: hydrateJawiFeedbackFromServer
  };

  function rfSvg(d, size) {
    var s = size || 14;
    return '<svg xmlns="http://www.w3.org/2000/svg" width="' + s + '" height="' + s + '" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' + d + '</svg>';
  }
  var TRASH_SVG = rfSvg('<path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/><line x1="10" x2="10" y1="11" y2="17"/><line x1="14" x2="14" y1="11" y2="17"/>', 14);
  var TRASH_LG_SVG = rfSvg('<path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/><line x1="10" x2="10" y1="11" y2="17"/><line x1="14" x2="14" y1="11" y2="17"/>', 20);
  var DOTS_SVG = '<svg xmlns="http://www.w3.org/2000/svg" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="5" r="1.2" fill="currentColor"/><circle cx="12" cy="12" r="1.2" fill="currentColor"/><circle cx="12" cy="19" r="1.2" fill="currentColor"/></svg>';
  var EDIT_SVG = rfSvg('<path d="M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z"/>', 14);
  var EYE_SVG = rfSvg('<path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0"/><circle cx="12" cy="12" r="3"/>', 14);
  var RF_ICONS = {
    shield: rfSvg('<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/>', 15),
    shieldSm: rfSvg('<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/>', 14),
    eye: EYE_SVG,
    lock: rfSvg('<rect x="3" y="11" width="18" height="11" rx="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>', 14),
    refresh: rfSvg('<path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16"/><path d="M16 16h5v5"/>', 14),
    logOut: rfSvg('<path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><polyline points="16 17 21 12 16 7"/><line x1="21" y1="12" x2="9" y2="12"/>', 14),
    close: rfSvg('<line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/>', 14),
    clipboard: rfSvg('<rect width="8" height="4" x="8" y="2" rx="1"/><path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2"/>', 14),
    users: rfSvg('<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/>', 14),
    userLg: rfSvg('<path d="M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2"/><circle cx="12" cy="7" r="4"/>', 24),
    userSm: rfSvg('<path d="M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2"/><circle cx="12" cy="7" r="4"/>', 16),
    mapPin: rfSvg('<path d="M20 10c0 6-8 12-8 12s-8-6-8-12a8 8 0 0 1 16 0Z"/><circle cx="12" cy="10" r="3"/>', 14),
    mapPinLg: rfSvg('<path d="M20 10c0 6-8 12-8 12s-8-6-8-12a8 8 0 0 1 16 0Z"/><circle cx="12" cy="10" r="3"/>', 24),
    folder: rfSvg('<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>', 14),
    folderPlus: rfSvg('<path d="M12 10v6"/><path d="M9 13h6"/><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>', 14),
    fileText: rfSvg('<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="16" y1="13" x2="8" y2="13"/><line x1="16" y1="17" x2="8" y2="17"/>', 14),
    fileTextLg: rfSvg('<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="16" y1="13" x2="8" y2="13"/><line x1="16" y1="17" x2="8" y2="17"/>', 24),
    trendingUp: rfSvg('<polyline points="22 7 13.5 15.5 8.5 10.5 2 17"/><polyline points="16 7 22 7 22 13"/>', 14),
    activity: rfSvg('<path d="M22 12h-4l-3 9L9 3l-3 9H2"/>', 14),
    search: rfSvg('<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>', 14),
    tag: rfSvg('<path d="M12 2H2v10l9.29 9.29c.94.94 2.48.94 3.42 0l6.58-6.58c.94-.94.94-2.48 0-3.42L12 2Z"/><path d="M7 7h.01"/>', 14),
    sliders: rfSvg('<line x1="4" x2="4" y1="21" y2="14"/><line x1="4" x2="4" y1="10" y2="3"/><line x1="12" x2="12" y1="21" y2="12"/><line x1="12" x2="12" y1="8" y2="3"/><line x1="20" x2="20" y1="21" y2="16"/><line x1="20" x2="20" y1="12" y2="3"/><line x1="2" x2="6" y1="14" y2="14"/><line x1="10" x2="14" y1="8" y2="8"/><line x1="18" x2="22" y1="16" y2="16"/>', 14),
    plus: rfSvg('<path d="M12 5v14"/><path d="M5 12h14"/>', 14),
    check: rfSvg('<polyline points="20 6 9 17 4 12"/>', 14),
    checkCircle: rfSvg('<path d="M22 11.08V12a10 10 0 1 1-5.93-9.14"/><polyline points="22 4 12 14.01 9 11.01"/>', 26),
    alertTriangle: rfSvg('<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z"/><line x1="12" y1="9" x2="12" y2="13"/><line x1="12" y1="17" x2="12.01" y2="17"/>', 15),
    upload: rfSvg('<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" y1="3" x2="12" y2="15"/>', 14),
    uploadLg: rfSvg('<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" y1="3" x2="12" y2="15"/>', 24),
    download: rfSvg('<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/>', 14),
    clock: rfSvg('<circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/>', 14),
    database: rfSvg('<ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5v14a9 3 0 0 0 18 0V5"/><path d="M3 12a9 3 0 0 0 18 0"/>', 14),
    sparkles: rfSvg('<path d="m12 3-1.912 5.813a2 2 0 0 1-1.275 1.275L3 12l5.813 1.912a2 2 0 0 1 1.275 1.275L12 21l1.912-5.813a2 2 0 0 1 1.275-1.275L21 12l-5.813-1.912a2 2 0 0 1-1.275-1.275L12 3Z"/>', 14),
    externalLink: rfSvg('<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>', 13),
    image: rfSvg('<rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="8.5" cy="8.5" r="1.5"/><path d="m21 15-5-5L5 21"/>', 14),
    hardDrive: rfSvg('<line x1="22" x2="2" y1="12" y2="12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/>', 14),
    scan: rfSvg('<path d="M3 7V5a2 2 0 0 1 2-2h2"/><path d="M17 3h2a2 2 0 0 1 2 2v2"/><path d="M21 17v2a2 2 0 0 1-2 2h-2"/><path d="M7 21H5a2 2 0 0 1-2-2v-2"/>', 14),
    globe: rfSvg('<circle cx="12" cy="12" r="10"/><line x1="2" y1="12" x2="22" y2="12"/><path d="M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z"/>', 14)
  };

  function fmtInlineCode(text) {
    return esc(text).replace(/`([^`]+)`/g, '<code class="rf-inline-code">$1</code>');
  }
  function fmtHealthStatus(st) {
    var s = String(st || 'CHECKING').toUpperCase();
    if (s === 'CRITICAL_OVERLOAD') return 'Critical Overload';
    if (s === 'WARNING') return 'Warning';
    if (s === 'HEALTHY') return 'Healthy';
    if (s === 'VERIFIED_INTACT') return 'Verified Intact';
    if (s === 'CHECKING') return 'Checking';
    return s.toLowerCase().replace(/_/g, ' ').replace(/\b\w/g, function (c) { return c.toUpperCase(); });
  }

  var state = {
    open: false,
    mode: 'admin',
    authed: false,
    user: '',
    tab: 'approvals',
    filter: 'all',
    search: '',
    requests: [],
    profiles: [],
    peopleGroups: [],
    selectedGroup: 'all',
    peopleGroupSearch: '',
    locations: [],
    locationGroups: [],
    selectedLocGroup: 'all',
    locGroupSearch: '',
    documents: [],
    documentGroups: [],
    selectedDocGroup: 'all',
    docGroupSearch: '',
    categories: [],
    docSort: 'newest',
    docCategoryFilter: 'all',
    docSourceFilter: 'all',
    preferencesData: null,
    auditData: null,
    auditChangeFilter: 'all',
    auditAiExplanation: '',
    auditAiSource: '',
    auditAiModel: '',
    auditAiLoading: false,
    behaviorData: null,
    diskScanResult: null,
    sqlInspectResult: null,
    health: null,
    integrity: null,
    labHtml: '',
    labFile: null,
    labFileName: '',
    labPreviewUrl: '',
    labMode: 'auto',
    labEnhancedUrl: '',
    labEnhancedMeta: null,
    testResultHtml: '',
    testPreview: '',
    testFile: null,
    testFileName: '',
    testThresholdPct: '88',
    testUnrecognized: false,
    testEnrollMode: 'existing',
    testEnrollFilter: '',
    testEnrollSlug: '',
    testEnrollNewName: '',
    testEnrollNewGroup: '',
    railEl: null,
    pollTimer: null,
    editingProfile: null,
    selectedPhoto: null,
    editingLoc: null,
    editingDoc: null
  };

  function restoreFocus(id, pos) {
    var el = document.getElementById(id);
    if (!el) return;
    el.focus();
    try {
      if (typeof pos === 'number' && typeof el.setSelectionRange === 'function') {
        el.setSelectionRange(pos, pos);
      }
    } catch (e) {}
  }

  function esc(v) {
    return String(v == null ? '' : v).replace(/[&<>"']/g, function (c) {
      return { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c];
    });
  }

  function apiUrl(path) {
    if (!path) return '';
    if (path.indexOf('http://') === 0 || path.indexOf('https://') === 0) return path;
    return API_BASE + path;
  }

  async function api(path, opts) {
    var cfg = Object.assign({ credentials: 'include' }, opts || {});
    var r = await fetch(apiUrl(path), cfg);
    var data = {};
    try { data = await r.json(); } catch (e) {}
    if (r.status === 401 && path !== '/admin/api/login' && path !== '/admin/api/session') {
      state.authed = false;
      render();
      throw new Error('Please sign in to the Admin Portal.');
    }
    return { ok: r.ok, status: r.status, data: data };
  }

  function toast(msg, ok) {
    var existing = document.querySelector('.rf-toast');
    if (existing) existing.remove();
    var el = document.createElement('div');
    el.className = 'rf-toast ' + (ok === false ? 'err' : 'ok');
    el.textContent = msg;
    document.body.appendChild(el);
    setTimeout(function () {
      el.style.opacity = '0';
      setTimeout(function () { el.remove(); }, 260);
    }, 3000);
  }

  // ─── Shared ArkibVision Structured Input Validation & AI Helpers ──────────
  function setFieldError(inputEl, message) {
    if (!inputEl) return;
    var field = inputEl.closest('.arkib-field, .rf-field, .ac-field');
    if (!field) {
      field = inputEl.parentElement;
    }
    if (!field) return;
    field.classList.add('is-invalid');
    inputEl.setAttribute('aria-invalid', 'true');
    var errEl = field.querySelector(':scope > .arkib-field-error');
    if (!errEl) {
      errEl = document.createElement('div');
      errEl.className = 'arkib-field-error';
      errEl.setAttribute('role', 'alert');
      if (inputEl.parentNode === field && inputEl.nextSibling) field.insertBefore(errEl, inputEl.nextSibling);
      else field.appendChild(errEl);
    }
    errEl.textContent = String(message || 'This field is invalid.');
    if (!inputEl.__arkibErrBound) {
      inputEl.__arkibErrBound = true;
      var clearSelf = function () { clearFieldError(inputEl); };
      inputEl.addEventListener('input', clearSelf);
      inputEl.addEventListener('change', clearSelf);
    }
  }

  function clearFieldError(inputEl) {
    if (!inputEl) return;
    var field = inputEl.closest('.arkib-field, .rf-field, .ac-field') || inputEl.parentElement;
    if (field) {
      field.classList.remove('is-invalid');
      var errEl = field.querySelector(':scope > .arkib-field-error');
      if (errEl) errEl.remove();
    }
    inputEl.removeAttribute('aria-invalid');
  }

  function clearFormErrors(containerEl) {
    if (!containerEl) return;
    containerEl.querySelectorAll('.is-invalid').forEach(function (f) {
      f.classList.remove('is-invalid');
    });
    containerEl.querySelectorAll('.arkib-field-error').forEach(function (e) {
      e.remove();
    });
    containerEl.querySelectorAll('[aria-invalid="true"]').forEach(function (el) {
      el.removeAttribute('aria-invalid');
    });
  }

  function isMissingDescription(val) {
    var s = String(val == null ? '' : val).trim().toLowerCase();
    return !s || s === 'unknown' || s === 'n/a' || s === 'none' || s === '-' || s === 'null' || s === 'no description' || s === 'no description yet.';
  }

  window.ArkibForm = {
    setFieldError: setFieldError,
    clearFieldError: clearFieldError,
    clearFormErrors: clearFormErrors,
    isMissingDescription: isMissingDescription
  };

  function personViewerItems(p) {
    if (!p || !Array.isArray(p.images)) return [];
    return p.images.map(function (im) {
      return {
        src: apiUrl(im.url),
        title: p.identity || 'Person Photo',
        subtitle: p.group || 'Unassigned',
        filename: im.filename || '',
        description: im.description || im.title || '',
        photograph_by: im.photograph_by || '',
        location: im.location || '',
        date: im.date || '',
        time: im.time || ''
      };
    });
  }

  function locationViewerItems(l) {
    if (!l || !Array.isArray(l.images)) return [];
    var extra = [];
    if (l.category) extra.push({ label: 'Category', value: l.category });
    if (l.parent_institution) extra.push({ label: 'Institution', value: l.parent_institution });
    var bldg = [l.building_or_wing, l.floor_or_room].filter(Boolean).join(' · ');
    if (bldg) extra.push({ label: 'Building / Room', value: bldg });
    if (l.address) extra.push({ label: 'Address', value: l.address });
    if (l.coordinates) extra.push({ label: 'Coordinates', value: l.coordinates });
    return l.images.map(function (im) {
      return {
        src: apiUrl(im.admin_url),
        title: l.name || 'Location Photo',
        subtitle: l.group || 'Unassigned',
        filename: im.filename || '',
        description: im.description || l.description || l.historical_significance || '',
        fields: extra
      };
    });
  }

  function documentViewerItems(d) {
    if (!d || !Array.isArray(d.files)) return [];
    var yr = d.year || (docYearNum(d) ? String(docYearNum(d)) : '');
    var extra = [];
    if (d.category) extra.push({ label: 'Category', value: d.category });
    if (yr) extra.push({ label: 'Year / Date', value: yr });
    if (d.author_or_source) extra.push({ label: 'Author / Source', value: d.author_or_source });
    if (d.script_type) extra.push({ label: 'Script / Language', value: d.script_type });
    if (d.group) extra.push({ label: 'Group Folder', value: d.group });
    return d.files.filter(function (f) { return f.is_image; }).map(function (f) {
      return {
        src: apiUrl(f.admin_url),
        title: d.title || d.slug || 'Document Image',
        subtitle: d.category || d.group || 'Archival Document',
        filename: f.filename || '',
        description: d.summary || '',
        fields: extra
      };
    });
  }

  function bindViewTriggers(container, attr, onOpen) {
    container.querySelectorAll('[' + attr + ']').forEach(function (el) {
      var slug = el.getAttribute(attr);
      el.onclick = function (e) {
        e.stopPropagation();
        onOpen(slug);
      };
      if (el.getAttribute('role') === 'button') {
        el.onkeydown = function (e) {
          if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault();
            onOpen(slug);
          }
        };
      }
    });
  }

  function openViewer(src, meta) {
    var gallery = (meta && Array.isArray(meta.gallery) && meta.gallery.length)
      ? meta.gallery
      : [Object.assign({ src: src }, meta || {})];
    var idx = (meta && typeof meta.index === 'number' && meta.index >= 0 && meta.index < gallery.length) ? meta.index : 0;

    var v = document.createElement('div');
    v.className = 'rf-viewer';
    v.setAttribute('role', 'dialog');
    v.setAttribute('aria-modal', 'true');

    var prevSvg = rfSvg('<polyline points="15 18 9 12 15 6"/>', 16);
    var nextSvg = rfSvg('<polyline points="9 18 15 12 9 6"/>', 16);

    function closeViewer() {
      document.removeEventListener('keydown', onKey);
      v.remove();
    }

    function onKey(e) {
      if (e.key === 'Escape') { closeViewer(); }
      else if (gallery.length > 1 && e.key === 'ArrowLeft') {
        idx = (idx - 1 + gallery.length) % gallery.length;
        draw();
      } else if (gallery.length > 1 && e.key === 'ArrowRight') {
        idx = (idx + 1) % gallery.length;
        draw();
      }
    }

    function draw() {
      var item = gallery[idx] || { src: src };
      var imgUrl = item.src || src;
      var fname = item.filename || '';
      if (!fname && imgUrl && imgUrl.indexOf('data:') !== 0 && imgUrl.indexOf('blob:') !== 0) {
        try { fname = decodeURIComponent(String(imgUrl).split('?')[0].split('/').pop() || ''); } catch (_) {}
      }
      var rows = [];
      if (item.photograph_by) rows.push({ label: 'Photograph By', value: item.photograph_by });
      if (item.location) rows.push({ label: 'Location', value: item.location });
      if (item.date) rows.push({ label: 'Date', value: item.date });
      if (item.time) rows.push({ label: 'Time', value: item.time });
      if (Array.isArray(item.fields)) {
        item.fields.forEach(function (f) {
          if (f && f.label && f.value) rows.push({ label: f.label, value: f.value });
        });
      }
      if (fname) rows.push({ label: 'Filename', value: fname, mono: true });

      var subParts = [];
      if (item.subtitle) subParts.push(item.subtitle);
      if (gallery.length > 1) subParts.push('Photo ' + (idx + 1) + ' of ' + gallery.length);

      var hasDesc = Boolean(item.description && String(item.description).trim());
      v.innerHTML =
        '<div class="rf-viewer-dialog">' +
        '<div class="rf-viewer-stage">' +
        (gallery.length > 1 ? '<button type="button" class="rf-viewer-nav rf-viewer-prev" id="rf-vw-prev" title="Previous image (Left Arrow)" aria-label="Previous image">' + prevSvg + '</button>' : '') +
        '<img src="' + esc(imgUrl) + '" alt="' + esc(item.title || fname || 'Image preview') + '"/>' +
        (gallery.length > 1 ? '<button type="button" class="rf-viewer-nav rf-viewer-next" id="rf-vw-next" title="Next image (Right Arrow)" aria-label="Next image">' + nextSvg + '</button>' : '') +
        '</div>' +
        '<aside class="rf-viewer-side">' +
        '<div class="rf-viewer-head">' +
        '<div><h3 class="rf-viewer-title">' + esc(item.title || 'Image Details') + '</h3>' +
        (subParts.length ? '<div class="rf-viewer-sub">' + esc(subParts.join(' · ')) + '</div>' : '') + '</div>' +
        '<button type="button" class="rf-viewer-close" id="rf-vw-close" title="Close (Esc)" aria-label="Close image viewer">' + RF_ICONS.close + '</button>' +
        '</div>' +
        '<div class="rf-viewer-body">' +
        (hasDesc ? '<div class="rf-viewer-desc-box"><span class="rf-viewer-lbl">Description</span><p class="rf-viewer-desc">' + esc(item.description) + '</p></div>' : '') +
        (rows.length
          ? '<div class="rf-viewer-meta-list">' + rows.map(function (r) {
              return '<div class="rf-viewer-meta-row"><span class="rf-viewer-lbl">' + esc(r.label) + '</span><div class="rf-viewer-val' + (r.mono ? ' mono' : '') + '">' + esc(r.value) + '</div></div>';
            }).join('') + '</div>'
          : (!hasDesc ? '<div class="rf-viewer-empty">No additional details recorded for this image.</div>' : '')) +
        '</div>' +
        '<div class="rf-viewer-foot">' +
        '<a class="rf-viewer-link" href="' + esc(imgUrl) + '" target="_blank" rel="noopener">' + RF_ICONS.externalLink + '<span>Open Full Size</span></a>' +
        '<button type="button" class="rf-btn rf-btn-sm" id="rf-vw-done">Close</button>' +
        '</div>' +
        '</aside>' +
        '</div>';

      v.querySelector('#rf-vw-close').onclick = closeViewer;
      v.querySelector('#rf-vw-done').onclick = closeViewer;
      var pBtn = v.querySelector('#rf-vw-prev');
      if (pBtn) pBtn.onclick = function (e) { e.stopPropagation(); idx = (idx - 1 + gallery.length) % gallery.length; draw(); };
      var nBtn = v.querySelector('#rf-vw-next');
      if (nBtn) nBtn.onclick = function (e) { e.stopPropagation(); idx = (idx + 1) % gallery.length; draw(); };
    }

    v.addEventListener('click', function (e) { if (e.target === v) closeViewer(); });
    document.addEventListener('keydown', onKey);
    draw();
    document.body.appendChild(v);
  }

  var _openMenuAnchor = null;
  function closeMenus() {
    _openMenuAnchor = null;
    document.querySelectorAll('.rf-menu-pop').forEach(function (m) { m.remove(); });
  }

  function openCardActionMenu(anchorBtn, items) {
    if (_openMenuAnchor === anchorBtn) {
      closeMenus();
      return;
    }
    closeMenus();
    _openMenuAnchor = anchorBtn;
    var rect = anchorBtn.getBoundingClientRect();
    var pop = document.createElement('div');
    pop.className = 'rf-menu-pop';
    pop.setAttribute('role', 'menu');
    pop.style.minWidth = '188px';

    items.forEach(function (item) {
      if (!item) return;
      if (item.divider) {
        var hr = document.createElement('div');
        hr.className = 'rf-menu-sep';
        pop.appendChild(hr);
        return;
      }
      if (item.href) {
        var a = document.createElement('a');
        a.className = 'rf-menu-item' + (item.danger ? ' danger' : '');
        a.href = item.href;
        if (item.download) a.setAttribute('download', item.download);
        a.innerHTML = (item.icon || '') + '<span>' + esc(item.label) + '</span>';
        a.onclick = function () {
          if (item.onClick) item.onClick();
          closeMenus();
        };
        pop.appendChild(a);
      } else {
        var b = document.createElement('button');
        b.type = 'button';
        b.className = 'rf-menu-item' + (item.danger ? ' danger' : '');
        b.innerHTML = (item.icon || '') + '<span>' + esc(item.label) + '</span>';
        b.onclick = function (e) {
          e.stopPropagation();
          closeMenus();
          if (item.onClick) item.onClick();
        };
        pop.appendChild(b);
      }
    });

    document.body.appendChild(pop);
    var popW = pop.offsetWidth || 190;
    var popH = pop.offsetHeight || 160;
    var top = rect.bottom + 6;
    if (top + popH > window.innerHeight - 10) {
      top = Math.max(8, rect.top - popH - 6);
    }
    var left = Math.min(window.innerWidth - popW - 10, Math.max(8, Math.round(rect.right - popW)));
    pop.style.top = Math.round(top) + 'px';
    pop.style.left = Math.round(left) + 'px';
  }

  function openFolderMenu(anchorBtn, opts) {
    closeMenus();
    var rect = anchorBtn.getBoundingClientRect();
    var pop = document.createElement('div');
    pop.className = 'rf-menu-pop';
    pop.setAttribute('role', 'menu');
    pop.style.top = Math.min(window.innerHeight - 110, Math.round(rect.bottom + 6)) + 'px';
    pop.style.left = Math.min(window.innerWidth - 190, Math.max(8, Math.round(rect.left - 120))) + 'px';
    pop.innerHTML =
      '<button type="button" class="rf-menu-item" data-act="rename">' + EDIT_SVG + '<span>Rename folder</span></button>' +
      '<button type="button" class="rf-menu-item danger" data-act="delete">' + TRASH_SVG + '<span>Delete folder</span></button>';
    pop.querySelector('[data-act="rename"]').onclick = function (e) {
      e.stopPropagation();
      closeMenus();
      if (opts.onRename) opts.onRename();
    };
    pop.querySelector('[data-act="delete"]').onclick = function (e) {
      e.stopPropagation();
      closeMenus();
      if (opts.onDelete) opts.onDelete();
    };
    document.body.appendChild(pop);
  }

  function openConfirmModal(opts) {
    closeMenus();
    var wrap = document.createElement('div');
    wrap.className = 'rf-modal-backdrop';
    wrap.style.zIndex = '90';
    wrap.innerHTML =
      '<div class="rf-modal" style="width:min(460px,100%)">' +
      '<div class="rf-confirm-icon">' + TRASH_LG_SVG + '</div>' +
      '<h2 style="margin-bottom:8px">' + esc(opts.title || 'Confirm Delete') + '</h2>' +
      '<p style="font-size:.86rem;color:rgb(var(--text-secondary));line-height:1.55;margin:0 0 18px">' + esc(opts.message || 'Are you sure you want to continue?') + '</p>' +
      '<div class="rf-actions" style="justify-content:flex-end;margin-top:0">' +
      '<button type="button" class="rf-btn" id="rf-cfm-cancel">Cancel</button>' +
      '<button type="button" class="rf-btn ' + (opts.primary ? 'rf-btn-primary' : 'rf-btn-danger-solid') + '" id="rf-cfm-ok">' + (opts.primary ? '' : TRASH_SVG) + '<span>' + esc(opts.confirmLabel || 'Delete') + '</span></button>' +
      '</div></div>';
    document.body.appendChild(wrap);
    var cancel = function () {
      wrap.remove();
      if (opts.onCancel) opts.onCancel();
    };
    wrap.onclick = function (e) { if (e.target === wrap) cancel(); };
    wrap.querySelector('#rf-cfm-cancel').onclick = cancel;
    wrap.querySelector('#rf-cfm-ok').onclick = async function () {
      var okBtn = wrap.querySelector('#rf-cfm-ok');
      okBtn.disabled = true;
      try {
        if (opts.onConfirm) await opts.onConfirm();
      } finally {
        wrap.remove();
      }
    };
  }

  function computeRailRight() {
    if (state.railEl && document.body.contains(state.railEl)) {
      var rect = state.railEl.getBoundingClientRect();
      if (rect.width >= 36 && rect.width <= 96) return Math.round(rect.right);
    }
    return 52;
  }

  function positionStage() {
    var stage = document.getElementById(STAGE_ID);
    if (stage) stage.style.left = computeRailRight() + 'px';
  }

  function ensureStage() {
    var stage = document.getElementById(STAGE_ID);
    if (!stage) {
      stage = document.createElement('div');
      stage.id = STAGE_ID;
      stage.className = 'arkib-portal';
      stage.setAttribute('role', 'region');
      stage.setAttribute('aria-label', 'Admin Portal');
      stage.style.display = 'none';
      document.body.appendChild(stage);
    }
    return stage;
  }

  function isGuest() {
    return state.mode === 'guest';
  }

  function setButtonActive(active) {
    var adminBtn = document.getElementById(BTN_ID);
    if (adminBtn) {
      var aOn = !!(active && !isGuest());
      adminBtn.classList.toggle('rf-active', aOn);
      adminBtn.setAttribute('aria-pressed', aOn ? 'true' : 'false');
    }
    var guestBtn = document.getElementById(GUEST_BTN_ID);
    if (guestBtn) {
      var gOn = !!(active && isGuest());
      guestBtn.classList.toggle('rf-active', gOn);
      guestBtn.setAttribute('aria-pressed', gOn ? 'true' : 'false');
    }
  }

  function fmtTime(iso) {
    if (!iso) return '—';
    try {
      var d = new Date(iso);
      if (isNaN(d.getTime())) return String(iso).replace('T', ' ').slice(0, 19);
      var diffSec = Math.max(0, Math.floor((Date.now() - d.getTime()) / 1000));
      var rel = diffSec < 60 ? 'just now'
        : diffSec < 3600 ? Math.floor(diffSec / 60) + 'm ago'
        : diffSec < 86400 ? Math.floor(diffSec / 3600) + 'h ago'
        : Math.floor(diffSec / 86400) + 'd ago';
      var formatted = d.toLocaleString(undefined, {
        day: '2-digit',
        month: 'short',
        year: 'numeric',
        hour: '2-digit',
        minute: '2-digit'
      });
      return formatted + ' · ' + rel;
    } catch (e) {
      return String(iso).replace('T', ' ').slice(0, 19);
    }
  }

  var _searchTrackTimer = null;
  function trackSearchDebounced(entityType, queryText) {
    clearTimeout(_searchTrackTimer);
    var q = String(queryText || '').trim();
    if ((!state.authed && !isGuest()) || q.length < 3) return;
    var endpoint = isGuest() ? '/guest/api/analytics/track' : '/admin/api/analytics/track';
    var src = isGuest() ? 'guest_search' : 'admin_search';
    _searchTrackTimer = setTimeout(function () {
      api(endpoint, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          source: src,
          query_text: q,
          entity_type: entityType || ''
        })
      }).catch(function () {});
    }, 1100);
  }

  function trackGuestView(entityType, slug, title, category) {
    if (!isGuest()) return;
    try {
      fetch(apiUrl('/guest/api/analytics/track'), {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          source: 'guest_view',
          entity_type: entityType || '',
          item_slug: slug || '',
          item_title: title || '',
          category: category || ''
        })
      }).catch(function () {});
    } catch (e) {}
  }

  function trackUserPref(evt) {
    if (isGuest() || !state.authed || !evt) return;
    try {
      api('/admin/api/preferences/track', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(Object.assign({
          timestamp: '',
          epoch_secs: 0,
          event_type: 'click_document',
          category: '',
          source: '',
          group_folder: '',
          year: '',
          tags: [],
          item_slug: '',
          item_title: ''
        }, evt))
      }).then(function () {
        api('/admin/api/preferences?ts=' + Date.now()).then(function (pr) {
          if (pr.ok && pr.data) state.preferencesData = pr.data;
        }).catch(function () {});
      }).catch(function () {});
    } catch (e) {}
  }

  var _tabFetchedAt = {};

  async function fetchHeavyTabData(tab, force) {
    if (!state.authed || isGuest()) return;
    var now = Date.now();
    if (!force && _tabFetchedAt[tab] && (now - _tabFetchedAt[tab]) < 8000) return;
    _tabFetchedAt[tab] = now;
    try {
      if (tab === 'audit') {
        var ar = await api('/admin/api/audit/dashboard?ts=' + now);
        if (ar.ok && ar.data) state.auditData = ar.data;
        render();
      } else if (tab === 'insights') {
        var br = await api('/admin/api/analytics/behavior?ts=' + now);
        if (br.ok && br.data) state.behaviorData = br.data;
        render();
      } else if (tab === 'system') {
        var hr = await api('/admin/api/system/health?ts=' + now);
        if (hr.ok) state.health = hr.data;
        render();
      } else if (tab === 'documents') {
        var pr = await api('/admin/api/preferences?ts=' + now);
        if (pr.ok && pr.data) state.preferencesData = pr.data;
        render();
      }
    } catch (e) {}
  }

  async function refreshAll(manual) {
    if (!state.authed) return;
    try {
      var ts = Date.now();
      var reqs = [
        api('/admin/api/requests?ts=' + ts),
        api('/admin/api/profiles?ts=' + ts),
        api('/admin/api/people-groups?ts=' + ts),
        api('/admin/api/locations?ts=' + ts),
        api('/admin/api/location-groups?ts=' + ts),
        api('/admin/api/documents?ts=' + ts),
        api('/admin/api/document-groups?ts=' + ts),
        api('/admin/api/categories?ts=' + ts)
      ];
      // Load heavy analytics/audit/system/preferences endpoints ONLY for the active tab (or explicit manual refresh)
      var wantHealth = manual || state.tab === 'system';
      var wantPrefs = manual || state.tab === 'documents';
      var wantAudit = manual || state.tab === 'audit';
      var wantBehavior = manual || state.tab === 'insights';
      if (wantHealth) reqs.push(api('/admin/api/system/health?ts=' + ts));
      if (wantPrefs) reqs.push(api('/admin/api/preferences?ts=' + ts));
      if (wantAudit) reqs.push(api('/admin/api/audit/dashboard?ts=' + ts));
      if (wantBehavior) reqs.push(api('/admin/api/analytics/behavior?ts=' + ts));

      var res = await Promise.all(reqs);
      if (res[0].ok && Array.isArray(res[0].data)) state.requests = res[0].data;
      if (res[1].ok && Array.isArray(res[1].data)) state.profiles = res[1].data;
      if (res[2].ok && Array.isArray(res[2].data)) state.peopleGroups = res[2].data;
      if (res[3].ok && Array.isArray(res[3].data)) state.locations = res[3].data;
      if (res[4].ok && Array.isArray(res[4].data)) state.locationGroups = res[4].data;
      if (res[5].ok && Array.isArray(res[5].data)) state.documents = res[5].data;
      if (res[6].ok && Array.isArray(res[6].data)) state.documentGroups = res[6].data;
      if (res[7].ok && Array.isArray(res[7].data)) state.categories = res[7].data;
      var idx = 8;
      if (wantHealth) {
        if (res[idx] && res[idx].ok) { state.health = res[idx].data; _tabFetchedAt.system = ts; }
        idx++;
      }
      if (wantPrefs) {
        if (res[idx] && res[idx].ok && res[idx].data) { state.preferencesData = res[idx].data; _tabFetchedAt.documents = ts; }
        idx++;
      }
      if (wantAudit) {
        if (res[idx] && res[idx].ok && res[idx].data) { state.auditData = res[idx].data; _tabFetchedAt.audit = ts; }
        idx++;
      }
      if (wantBehavior) {
        if (res[idx] && res[idx].ok && res[idx].data) { state.behaviorData = res[idx].data; _tabFetchedAt.insights = ts; }
      }
      render();
      if (manual) toast('Admin data refreshed');
    } catch (e) {}
  }

  async function refreshGuestAll(manual) {
    try {
      var res = await Promise.all([
        api('/guest/api/profiles?ts=' + Date.now()),
        api('/guest/api/people-groups?ts=' + Date.now()),
        api('/guest/api/locations?ts=' + Date.now()),
        api('/guest/api/location-groups?ts=' + Date.now()),
        api('/guest/api/documents?ts=' + Date.now()),
        api('/guest/api/document-groups?ts=' + Date.now()),
        api('/guest/api/categories?ts=' + Date.now())
      ]);
      if (res[0].ok && Array.isArray(res[0].data)) state.profiles = res[0].data;
      if (res[1].ok && Array.isArray(res[1].data)) state.peopleGroups = res[1].data;
      if (res[2].ok && Array.isArray(res[2].data)) state.locations = res[2].data;
      if (res[3].ok && Array.isArray(res[3].data)) state.locationGroups = res[3].data;
      if (res[4].ok && Array.isArray(res[4].data)) state.documents = res[4].data;
      if (res[5].ok && Array.isArray(res[5].data)) state.documentGroups = res[5].data;
      if (res[6].ok && Array.isArray(res[6].data)) state.categories = res[6].data;
      state.requests = [];
      state.health = null;
      state.preferencesData = null;
      state.auditData = null;
      state.behaviorData = null;
      render();
      if (manual) toast('Archive data refreshed');
    } catch (e) {
      toast('Could not reach local ArkibVision service (port 8005).', false);
    }
  }

  async function checkSessionAndLoad() {
    try {
      var r = await api('/admin/api/session?ts=' + Date.now());
      state.authed = !!(r.ok && r.data && r.data.authenticated);
      state.user = (r.data && r.data.user) || '';
    } catch (e) {
      state.authed = false;
    }
    render();
    if (state.authed) await refreshAll(false);
  }

  function openAdmin() {
    if (typeof window.ArkibCloseCanvas === 'function') {
      try { window.ArkibCloseCanvas(); } catch (_) {}
    }
    document.body.classList.remove('ac-canvas-open');
    var closeDrawerBtn = document.querySelector('[data-testid="close-sidebar-button"]');
    if (closeDrawerBtn) {
      try { closeDrawerBtn.click(); } catch (e) {}
    }
    var stage = ensureStage();
    stage.setAttribute('aria-label', 'Admin Portal');
    state.mode = 'admin';
    state.open = true;
    positionStage();
    stage.style.display = 'block';
    setButtonActive(true);
    setTimeout(positionStage, 120);
    checkSessionAndLoad();
    if (!state.pollTimer) {
      state.pollTimer = setInterval(function () {
        if (!document.hidden && state.open && !isGuest() && state.authed && !document.querySelector('.rf-modal-backdrop')) {
          api('/admin/api/requests?ts=' + Date.now()).then(function (r) {
            if (r.ok && Array.isArray(r.data)) {
              state.requests = r.data;
              if (state.tab === 'approvals') renderBody();
              updatePendingBadge();
            }
          }).catch(function () {});
        }
      }, 8000);
    }
  }

  function openGuest() {
    if (typeof window.ArkibCloseCanvas === 'function') {
      try { window.ArkibCloseCanvas(); } catch (_) {}
    }
    document.body.classList.remove('ac-canvas-open');
    var closeDrawerBtn = document.querySelector('[data-testid="close-sidebar-button"]');
    if (closeDrawerBtn) {
      try { closeDrawerBtn.click(); } catch (e) {}
    }
    var stage = ensureStage();
    stage.setAttribute('aria-label', 'Guest Portal (Read-Only)');
    state.mode = 'guest';
    state.open = true;
    if (GUEST_TABS.indexOf(state.tab) === -1) state.tab = 'people';
    if (state.docSort === 'for_you') state.docSort = 'newest';
    state.testUnrecognized = false;
    positionStage();
    stage.style.display = 'block';
    setButtonActive(true);
    setTimeout(positionStage, 120);
    render();
    refreshGuestAll(false);
  }

  function closeAdmin() {
    if (!state.open) return;
    state.open = false;
    var stage = document.getElementById(STAGE_ID);
    if (stage) stage.style.display = 'none';
    setButtonActive(false);
  }

  function updatePendingBadge() {
    var b = document.getElementById('rf-pending-badge');
    if (b) {
      var cnt = state.requests.filter(function (x) { return x.status === 'pending'; }).length;
      b.textContent = String(cnt);
    }
  }

  function render() {
    var stage = ensureStage();
    var guestMode = isGuest();
    if (!guestMode && !state.authed) {
      stage.innerHTML =
        '<div class="rf-login-wrap"><div class="rf-login-card">' +
        '<span class="rf-pill">' + RF_ICONS.shieldSm + '<span>ArkibVision · Admin Portal</span></span>' +
        '<h2>Sign in to Admin Portal</h2>' +
        '<p>Manage approvals, enrolled people, archival locations, documents, file integrity, and system health right inside LibreChat.</p>' +
        '<form id="rf-login-form" novalidate>' +
        '<div class="rf-field arkib-field" style="margin-bottom:14px"><label class="arkib-label" for="rf-u">Username</label><input class="rf-input arkib-input" id="rf-u" placeholder="Enter username" autocomplete="username" required/></div>' +
        '<div class="rf-field arkib-field" style="margin-bottom:18px"><label class="arkib-label" for="rf-p">Password</label><input class="rf-input arkib-input" id="rf-p" type="password" placeholder="Enter password" autocomplete="current-password" required/></div>' +
        '<button type="submit" class="rf-btn rf-btn-primary" style="width:100%;height:40px">Sign in</button>' +
        '</form>' +
        '</div></div>';
      var form = document.getElementById('rf-login-form');
      form.addEventListener('submit', async function (ev) {
        ev.preventDefault();
        clearFormErrors(form);
        var uEl = document.getElementById('rf-u');
        var pEl = document.getElementById('rf-p');
        var uVal = uEl.value.trim();
        var pVal = pEl.value;
        var hasErr = false;
        if (!uVal) { setFieldError(uEl, 'Username is required.'); hasErr = true; }
        if (!pVal) { setFieldError(pEl, 'Password is required.'); hasErr = true; }
        if (hasErr) { (uVal ? pEl : uEl).focus(); return; }
        try {
          var lcUserId = '';
          try {
            var uResp = await fetch('/api/user', { credentials: 'include' });
            if (uResp && uResp.ok) {
              var uJson = await uResp.json();
              lcUserId = String((uJson && (uJson._id || uJson.id || (uJson.user && (uJson.user._id || uJson.user.id)))) || '').trim();
            }
          } catch (_) {}
          var loginBody = {
            username: uVal,
            password: pVal
          };
          if (lcUserId) loginBody.librechat_user_id = lcUserId;
          var r = await api('/admin/api/login', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(loginBody)
          });
          if (!r.ok) {
            setFieldError(pEl, (r.data && r.data.reason) || 'Invalid username or password.');
            pEl.focus();
            return;
          }
          state.authed = true;
          state.user = (r.data && r.data.user) || 'admin';
          try { window.dispatchEvent(new CustomEvent('arkib-admin-auth-changed', { detail: { authed: true } })); } catch (_) {}
          render();
          await refreshAll(false);
          toast('Signed in to Admin Portal');
        } catch (e) {
          setFieldError(pEl, 'Could not reach local ArkibVision service (port 8005).');
        }
      });
      return;
    }

    if (guestMode && GUEST_TABS.indexOf(state.tab) === -1) {
      state.tab = 'people';
    }

    var pendingCnt = state.requests.filter(function (x) { return x.status === 'pending'; }).length;
    var auditSnap = state.auditData && state.auditData.snapshot;
    var auditAlertsCnt = auditSnap
      ? ((auditSnap.rule_alerts ? auditSnap.rule_alerts.length : 0) + (auditSnap.statistical_outliers ? auditSnap.statistical_outliers.length : 0))
      : 0;
    var tabs = guestMode ? [
      { id: 'people', label: 'People', icon: RF_ICONS.users, count: state.profiles.length },
      { id: 'locations', label: 'Locations', icon: RF_ICONS.mapPin, count: state.locations.length },
      { id: 'documents', label: 'Documents', icon: RF_ICONS.fileText, count: state.documents.length },
      { id: 'test', label: 'Test Face', icon: RF_ICONS.scan }
    ] : [
      { id: 'approvals', label: 'Approvals', icon: RF_ICONS.clipboard, count: pendingCnt },
      { id: 'people', label: 'People', icon: RF_ICONS.users, count: state.profiles.length },
      { id: 'locations', label: 'Locations', icon: RF_ICONS.mapPin, count: state.locations.length },
      { id: 'documents', label: 'Documents', icon: RF_ICONS.fileText, count: state.documents.length },
      { id: 'insights', label: 'Insights', icon: RF_ICONS.trendingUp },
      { id: 'audit', label: 'Audit', icon: RF_ICONS.shieldSm, count: auditAlertsCnt > 0 ? auditAlertsCnt : undefined },
      { id: 'system', label: 'System & Lab', icon: RF_ICONS.activity },
      { id: 'test', label: 'Test Face', icon: RF_ICONS.scan }
    ];

    var brandHtml = guestMode
      ? '<div class="rf-brand">' + RF_ICONS.eye + '<span>Guest Portal</span><span class="rf-pill rf-pill-guest"><span class="rf-status-dot"></span><span>Read-Only</span></span></div>'
      : '<div class="rf-brand">' + RF_ICONS.shield + '<span>Admin Portal</span><span class="rf-pill"><span class="rf-status-dot"></span><span>Local AI</span></span></div>';

    var actionsHtml = guestMode
      ? '<div class="rf-header-actions">' +
        '<button type="button" class="rf-ghost-btn" id="rf-refresh-btn">' + RF_ICONS.refresh + '<span>Refresh</span></button>' +
        '<button type="button" class="rf-ghost-btn" id="rf-guest-close-btn">' + RF_ICONS.close + '<span>Close</span></button>' +
        '</div>'
      : '<div class="rf-header-actions">' +
        '<button type="button" class="rf-ghost-btn" id="rf-refresh-btn">' + RF_ICONS.refresh + '<span>Refresh</span></button>' +
        '<button type="button" class="rf-ghost-btn" id="rf-logout-btn">' + RF_ICONS.logOut + '<span>Log out</span></button>' +
        '</div>';

    var guestBannerHtml = guestMode
      ? '<div class="rf-guest-banner">' + RF_ICONS.lock + '<span><strong>Guest Read-Only View</strong> — Browse enrolled people, archival locations, digitized documents, and test face recognition. Editing and enrollment require Admin access.</span></div>'
      : '';

    stage.innerHTML =
      '<div class="rf-shell' + (guestMode ? ' rf-shell-guest' : '') + '">' +
      '<header class="rf-header">' +
      brandHtml +
      '<nav class="rf-tabs" role="tablist" aria-label="Portal Navigation">' +
      tabs.map(function (t) {
        var cntHtml = typeof t.count === 'number'
          ? '<span class="rf-tab-count"' + (t.id === 'approvals' ? ' id="rf-pending-badge"' : '') + '>' + t.count + '</span>'
          : '';
        return '<button type="button" role="tab" aria-selected="' + (state.tab === t.id ? 'true' : 'false') + '" class="rf-tab' + (state.tab === t.id ? ' active' : '') + '" data-rf-tab="' + t.id + '">' + t.icon + '<span>' + t.label + '</span>' + cntHtml + '</button>';
      }).join('') +
      '</nav>' +
      actionsHtml +
      '</header>' +
      guestBannerHtml +
      '<main class="rf-main" id="rf-main-body"></main>' +
      '</div>';

    stage.querySelectorAll('[data-rf-tab]').forEach(function (b) {
      b.addEventListener('click', function () {
        var nextTab = b.getAttribute('data-rf-tab');
        if (guestMode && GUEST_TABS.indexOf(nextTab) === -1) return;
        state.tab = nextTab;
        state.search = '';
        render();
        if (!guestMode && (nextTab === 'audit' || nextTab === 'insights' || nextTab === 'system' || nextTab === 'documents')) {
          fetchHeavyTabData(nextTab, false);
        }
      });
    });
    document.getElementById('rf-refresh-btn').addEventListener('click', function () {
      if (guestMode) refreshGuestAll(true);
      else refreshAll(true);
    });
    var logoutBtn = document.getElementById('rf-logout-btn');
    if (logoutBtn) {
      logoutBtn.addEventListener('click', async function () {
        await api('/admin/api/logout', { method: 'POST' });
        state.authed = false;
        try { window.dispatchEvent(new CustomEvent('arkib-admin-auth-changed', { detail: { authed: false } })); } catch (_) {}
        render();
        toast('Signed out');
      });
    }
    var guestCloseBtn = document.getElementById('rf-guest-close-btn');
    if (guestCloseBtn) {
      guestCloseBtn.addEventListener('click', closeAdmin);
    }

    renderBody();
  }

  function renderBody() {
    var body = document.getElementById('rf-main-body');
    if (!body) return;
    if (isGuest()) {
      if (state.tab === 'people') renderPeople(body);
      else if (state.tab === 'locations') renderLocations(body);
      else if (state.tab === 'documents') renderDocuments(body);
      else if (state.tab === 'test') renderTestFace(body);
      else {
        state.tab = 'people';
        renderPeople(body);
      }
      return;
    }
    if (state.tab === 'approvals') renderApprovals(body);
    else if (state.tab === 'people') renderPeople(body);
    else if (state.tab === 'locations') renderLocations(body);
    else if (state.tab === 'documents') renderDocuments(body);
    else if (state.tab === 'insights') renderInsights(body);
    else if (state.tab === 'audit') renderAudit(body);
    else if (state.tab === 'system') renderSystem(body);
    else if (state.tab === 'test') renderTestFace(body);
  }

  // ─── Tab 1: Approvals ─────────────────────────────────────────────────────
  function renderApprovals(body) {
    var pending = state.requests.filter(function (x) { return x.status === 'pending'; });
    var isEnrollType = function (t) { return t === 'enrollment' || t === 'face_enrollment'; };
    var enrollCnt = pending.filter(function (x) { return isEnrollType(x.request_type); }).length;
    var updateCnt = pending.filter(function (x) { return x.request_type === 'metadata_update'; }).length;
    var ocrCnt = pending.filter(function (x) { return x.request_type === 'ocr_correction'; }).length;
    var q = state.search.toLowerCase();
    var visible = pending.filter(function (x) {
      var mf = state.filter === 'all' ||
        (state.filter === 'enrollment' ? isEnrollType(x.request_type) : x.request_type === state.filter);
      var ms = !q || (String(x.name || '') + ' ' + String(x.id || '') + ' ' + String(x.document_slug || '')).toLowerCase().indexOf(q) !== -1;
      return mf && ms;
    });

    body.innerHTML =
      '<div class="rf-section-head"><div><h2>Requests Awaiting Approval</h2><p>Review guest enrollment, profile update, and Jawi OCR correction requests before committing them to the trusted archive.</p></div></div>' +
      '<div class="rf-stat-strip">' +
      '<div class="rf-stat-cell"><span>Waiting for review</span><strong>' + pending.length + '</strong></div>' +
      '<div class="rf-stat-cell"><span>New enrollments</span><strong>' + enrollCnt + '</strong></div>' +
      '<div class="rf-stat-cell"><span>Profile updates</span><strong>' + updateCnt + '</strong></div>' +
      '<div class="rf-stat-cell"><span>OCR corrections</span><strong>' + ocrCnt + '</strong></div>' +
      '</div>' +
      '<div class="rf-toolbar">' +
      '<div class="rf-search-wrap">' +
      '<span class="rf-search-ico">' + RF_ICONS.search + '</span>' +
      '<input class="rf-search-input" id="rf-req-search" type="search" placeholder="Search by name, document, or request ID…" value="' + esc(state.search) + '"/>' +
      '</div>' +
      '<div class="rf-seg-group" role="group" aria-label="Filter pending requests">' +
      ['all', 'enrollment', 'metadata_update', 'ocr_correction'].map(function (f) {
        var lbl = f === 'all' ? 'All' : f === 'enrollment' ? 'Enrollments' : f === 'metadata_update' ? 'Updates' : 'OCR Edits';
        return '<button type="button" class="rf-seg-btn' + (state.filter === f ? ' active' : '') + '" data-rf-flt="' + f + '">' + lbl + '</button>';
      }).join('') +
      '</div>' +
      '</div>' +
      '<div class="rf-grid">' +
      (visible.length ? visible.map(function (req) {
        if (req.request_type === 'ocr_correction') {
          var pairs = Array.isArray(req.lexicon_suggestions) ? req.lexicon_suggestions : [];
          var lexHtml = pairs.length
            ? '<div style="margin-top:6px;padding:7px 9px;border-radius:6px;background:var(--ap-surface);border:1px solid var(--ap-border);font-size:.75rem">' +
              '<strong>DBP Lexicon Pairs (' + pairs.length + '):</strong> ' +
              pairs.map(function (p) { return esc(p.jawi || '') + ' → ' + esc(p.rumi || ''); }).join(', ') +
              '<label style="display:flex;align-items:center;gap:6px;margin-top:5px;cursor:pointer">' +
              '<input type="checkbox" checked data-rf-lex-chk="' + esc(req.id) + '"/> Add pairs to DBP lexicon (dbp_jawi_rumi.tsv)</label></div>'
            : '';
          return '<article class="rf-card rf-card-col">' +
            '<div style="display:flex;justify-content:space-between;align-items:center;gap:8px"><strong style="display:inline-flex;align-items:center;gap:6px">' + RF_ICONS.fileText + '<span>' + esc(req.document_title || req.name || 'Jawi OCR Correction') + '</span></strong><span class="rf-meta" style="margin:0">' + esc(req.id) + '</span></div>' +
            (req.edited_jawi_text ? '<div dir="rtl" style="padding:7px 9px;border-radius:6px;background:var(--ap-surface);border:1px solid var(--ap-border);font-family:Amiri,Traditional Arabic,serif;font-size:1.05rem;max-height:90px;overflow:auto">' + esc(req.edited_jawi_text) + '</div>' : '') +
            (req.edited_rumi_text ? '<div style="padding:7px 9px;border-radius:6px;background:var(--ap-ok-bg);font-size:.8rem;max-height:90px;overflow:auto"><strong>Rumi:</strong> ' + esc(req.edited_rumi_text) + '</div>' : '') +
            (req.note ? '<div style="font-size:.76rem;color:var(--ap-text-secondary)"><strong>Note:</strong> ' + esc(req.note) + '</div>' : '') +
            lexHtml +
            '<div class="rf-actions">' +
            '<button type="button" class="rf-btn rf-btn-ok" style="flex:1" data-rf-act="approve" data-rf-id="' + esc(req.id) + '">' + RF_ICONS.check + '<span>Approve</span></button>' +
            '<button type="button" class="rf-btn rf-btn-danger" style="flex:1" data-rf-act="reject" data-rf-id="' + esc(req.id) + '">' + TRASH_SVG + '<span>Reject</span></button>' +
            '</div></article>';
        }
        var meta = req.metadata || {};
        var kind = req.request_type === 'metadata_update' ? 'Profile update' : 'New enrollment';
        var srcImg = apiUrl('/admin/images/source/' + encodeURIComponent(req.id));
        var cropImg = apiUrl('/admin/images/crop/' + encodeURIComponent(req.id));
        var rows = [
          ['Action', kind],
          ['Submitted', new Date(req.submitted_at || Date.now()).toLocaleString()],
          ['Group', meta.group],
          ['Description', meta.description],
          ['Location', meta.location],
          ['Note', req.note]
        ].filter(function (p) { return p[1]; }).map(function (p) {
          return '<div><strong>' + esc(p[0]) + ':</strong> ' + esc(p[1]) + '</div>';
        }).join('');
        return '<article class="rf-card rf-card-col">' +
          '<div style="display:flex;justify-content:space-between;align-items:center;gap:8px"><strong>' + esc(req.name || 'Unknown') + '</strong><span class="rf-meta" style="margin:0">' + esc(req.id) + '</span></div>' +
          '<div style="display:grid;grid-template-columns:1fr 1fr;gap:8px">' +
          '<img src="' + esc(srcImg) + '" alt="Source" style="width:100%;height:130px;object-fit:cover;border-radius:8px;border:1px solid var(--ap-border)" onerror="this.style.opacity=\'.25\'"/>' +
          '<img src="' + esc(cropImg) + '" alt="Crop" style="width:100%;height:130px;object-fit:cover;border-radius:8px;border:1px solid var(--ap-border)" onerror="this.style.opacity=\'.25\'"/>' +
          '</div>' +
          '<div style="font-size:.8rem;color:var(--ap-text-secondary);line-height:1.55">' + rows + '</div>' +
          '<div class="rf-actions">' +
          '<button type="button" class="rf-btn rf-btn-ok" style="flex:1" data-rf-act="approve" data-rf-id="' + esc(req.id) + '">' + RF_ICONS.check + '<span>Approve</span></button>' +
          '<button type="button" class="rf-btn rf-btn-danger" style="flex:1" data-rf-act="reject" data-rf-id="' + esc(req.id) + '">' + TRASH_SVG + '<span>Reject</span></button>' +
          '</div></article>';
      }).join('') : '<div class="rf-empty rf-empty-clean"><div class="rf-empty-icon">' + RF_ICONS.checkCircle + '</div><strong>All clear</strong><span style="font-size:.82rem">No pending requests need your attention.</span></div>') +
      '</div>';

    document.getElementById('rf-req-search').addEventListener('input', function (e) {
      var pos = e.target.selectionStart;
      state.search = e.target.value;
      renderApprovals(body);
      restoreFocus('rf-req-search', pos);
    });
    body.querySelectorAll('[data-rf-flt]').forEach(function (b) {
      b.addEventListener('click', function () {
        state.filter = b.getAttribute('data-rf-flt');
        renderApprovals(body);
      });
    });
    body.querySelectorAll('[data-rf-act]').forEach(function (b) {
      b.addEventListener('click', function () {
        var act = b.getAttribute('data-rf-act');
        var id = b.getAttribute('data-rf-id');
        var req = state.requests.find(function (x) { return x.id === id; });
        var lexChk = body.querySelector('[data-rf-lex-chk="' + id + '"]');
        var addLex = lexChk ? !!lexChk.checked : true;
        var runAct = async function () {
          b.disabled = true;
          try {
            var opts = { method: 'POST' };
            if (act === 'approve') {
              opts.headers = { 'Content-Type': 'application/json' };
              opts.body = JSON.stringify({ add_to_lexicon: addLex });
            }
            var r = await api('/admin/api/' + act + '/' + encodeURIComponent(id), opts);
            if (r.ok) {
              toast(act === 'approve' ? 'Approved: ' + (r.data.identity || id) : 'Rejected request: ' + id, act === 'approve');
              await refreshAll(false);
            } else {
              toast('Error: ' + (r.data.reason || 'failed'), false);
              b.disabled = false;
            }
          } catch (err) { toast('Error: ' + err.message, false); b.disabled = false; }
        };
        if (act === 'reject') {
          openConfirmModal({
            title: 'Reject Request',
            message: 'Reject pending request ' + id + (req && req.name ? ' for ' + req.name : '') + '? The staged request will be marked rejected.',
            confirmLabel: 'Reject Request',
            onConfirm: runAct
          });
        } else {
          runAct();
        }
      });
    });
  }

  // ─── Tab 2: Enrolled People (with Maintainable Group Folders) ─────────────
  function personGroupSlug(p) {
    return String(p.group_slug || '').trim().toLowerCase();
  }

  function openGuestPersonModal(p) {
    if (!p) return;
    var guestMode = isGuest();
    if (guestMode) trackGuestView('profile', p.slug, p.identity, p.group || '');
    var imgs = Array.isArray(p.images) ? p.images : [];
    var viewerItems = personViewerItems(p);

    var pubEntries = [];
    var privEntries = [];
    if (p.other_details && typeof p.other_details === 'object') {
      Object.keys(p.other_details).forEach(function (k) {
        var v = p.other_details[k];
        var val = v && typeof v === 'object' ? (v.value || '') : String(v || '');
        var vis = v && typeof v === 'object' ? String(v.visibility || 'public').toLowerCase() : 'public';
        if (!String(val).trim()) return;
        if (vis === 'private') privEntries.push([k, val]);
        else pubEntries.push([k, val]);
      });
    }

    var publicDataHtml =
      '<h3 class="rf-guest-sec-head">' + RF_ICONS.globe + '<span>Public Data</span></h3>' +
      (pubEntries.length
        ? '<div class="rf-guest-kv-grid">' + pubEntries.map(function (pair) {
            return '<div class="rf-guest-kv"><span>' + esc(pair[0]) + '</span><strong>' + esc(pair[1]) + '</strong></div>';
          }).join('') + '</div>'
        : '<div class="rf-empty" style="padding:14px">No additional public data recorded.</div>');

    var privateDataHtml = (!guestMode && privEntries.length)
      ? '<h3 class="rf-guest-sec-head">' + RF_ICONS.lock + '<span>Private Data (Admin Only)</span></h3>' +
        '<div class="rf-guest-kv-grid">' + privEntries.map(function (pair) {
          return '<div class="rf-guest-kv"><span>' + esc(pair[0]) + '</span><strong>' + esc(pair[1]) + '</strong></div>';
        }).join('') + '</div>'
      : '';

    var wrap = document.createElement('div');
    wrap.className = 'rf-modal-backdrop';
    wrap.innerHTML =
      '<div class="rf-modal" style="width:min(700px,100%)">' +
      '<div class="rf-modal-head"><div><span class="rf-pill ' + (guestMode ? 'rf-pill-guest' : '') + '" style="margin-bottom:6px;display:inline-flex">' + RF_ICONS.eye + '<span>' + (guestMode ? 'Read-Only Profile' : 'Profile Details') + '</span></span><h2>' + esc(p.identity) + '</h2></div>' +
      '<div style="display:flex;gap:8px">' +
      (guestMode ? '' : '<button type="button" class="rf-btn rf-btn-primary rf-btn-sm" id="rf-gp-edit">' + EDIT_SVG + '<span>Edit</span></button>') +
      '<button type="button" class="rf-btn rf-btn-sm" id="rf-gp-close">' + RF_ICONS.close + '<span>Close</span></button></div></div>' +
      '<div class="rf-guest-kv-grid">' +
      '<div class="rf-guest-kv"><span>Group Folder</span><strong>' + esc(p.group || 'Unassigned') + '</strong></div>' +
      '<div class="rf-guest-kv"><span>Guest Visibility</span><strong>' + (p.guest_visibility === 'public_archive' ? 'Public Archive — Guest Allowed' : 'Restricted — Staff Only') + '</strong></div>' +
      '<div class="rf-guest-kv"><span>Biometric Vectors</span><strong>' + Number(p.vector_count || 0) + ' vector(s) · ' + imgs.length + ' photo(s)</strong></div>' +
      (p.address ? '<div class="rf-guest-kv rf-guest-kv-full"><span>Address / Affiliation</span><strong>' + esc(p.address) + '</strong></div>' : '') +
      '<div class="rf-guest-kv rf-guest-kv-full"><span>Notes &amp; Biography</span><p style="margin:4px 0 0;white-space:pre-wrap;line-height:1.55">' + esc(p.notes || p.description || 'No additional notes recorded.') + '</p></div>' +
      '</div>' +
      publicDataHtml +
      privateDataHtml +
      '<h3 class="rf-guest-sec-head">' + RF_ICONS.image + '<span>Reference Photos (' + imgs.length + ')</span></h3>' +
      (imgs.length
        ? '<div class="rf-guest-gallery">' + imgs.map(function (im, idx) {
            var cap = im.title || im.description || im.location || im.filename || '';
            return '<figure class="rf-guest-photo" data-rf-zoom-idx="' + idx + '" title="Click to inspect photo and details">' +
              '<img src="' + esc(apiUrl(im.url)) + '" alt="' + esc(cap || p.identity) + '"/>' +
              (cap ? '<figcaption>' + esc(cap) + '</figcaption>' : '') +
              '</figure>';
          }).join('') + '</div>'
        : '<div class="rf-empty">No reference photos available.</div>') +
      '</div>';
    document.body.appendChild(wrap);
    wrap.onclick = function (e) { if (e.target === wrap) wrap.remove(); };
    wrap.querySelector('#rf-gp-close').onclick = function () { wrap.remove(); };
    var gpEdit = wrap.querySelector('#rf-gp-edit');
    if (gpEdit) gpEdit.onclick = function () { wrap.remove(); openPersonModal(p); };
    wrap.querySelectorAll('[data-rf-zoom-idx]').forEach(function (el) {
      el.onclick = function () {
        var i = Number(el.getAttribute('data-rf-zoom-idx')) || 0;
        openViewer(viewerItems[i].src, { gallery: viewerItems, index: i });
      };
    });
  }

  function renderPeople(body) {
    closeMenus();
    var guestMode = isGuest();
    var q = state.search.toLowerCase();
    var validSlugs = {};
    state.peopleGroups.forEach(function (g) { validSlugs[String(g.slug || '').toLowerCase()] = true; });
    if (state.selectedGroup !== 'all' && state.selectedGroup !== 'unassigned' && !validSlugs[state.selectedGroup]) {
      state.selectedGroup = 'all';
    }

    var unassignedCnt = state.profiles.filter(function (p) { return !personGroupSlug(p); }).length;
    var activeGroupObj = state.peopleGroups.find(function (g) { return String(g.slug || '').toLowerCase() === state.selectedGroup; });

    var list = state.profiles.filter(function (p) {
      var gs = personGroupSlug(p);
      if (state.selectedGroup === 'unassigned' && gs) return false;
      if (state.selectedGroup !== 'all' && state.selectedGroup !== 'unassigned' && gs !== state.selectedGroup) return false;
      if (!q) return true;
      var pubSearch = '';
      if (p.other_details && typeof p.other_details === 'object') {
        Object.keys(p.other_details).forEach(function (k) {
          var v = p.other_details[k];
          var vis = v && typeof v === 'object' ? String(v.visibility || 'public').toLowerCase() : 'public';
          if (guestMode && vis === 'private') return;
          var val = v && typeof v === 'object' ? (v.value || '') : String(v || '');
          pubSearch += ' ' + k + ' ' + val;
        });
      }
      return (p.identity + ' ' + (p.group || '') + ' ' + (p.address || '') + ' ' + (p.notes || '') + ' ' + (p.description || '') + pubSearch).toLowerCase().indexOf(q) !== -1;
    });

    var folderDropdownHtml =
      '<select class="rf-filter-select" id="rf-ppl-grp-sel" aria-label="Filter by group folder">' +
      '<option value="all"' + (state.selectedGroup === 'all' ? ' selected' : '') + '>Folder: All (' + state.profiles.length + ')</option>' +
      state.peopleGroups.map(function (g) {
        var gs = String(g.slug || '').toLowerCase();
        var cnt = state.profiles.filter(function (p) { return personGroupSlug(p) === gs; }).length;
        return '<option value="' + esc(gs) + '"' + (state.selectedGroup === gs ? ' selected' : '') + '>Folder: ' + esc(g.name) + ' (' + cnt + ')</option>';
      }).join('') +
      '<option value="unassigned"' + (state.selectedGroup === 'unassigned' ? ' selected' : '') + '>Folder: Unassigned (' + unassignedCnt + ')</option>' +
      '</select>' +
      (!guestMode && activeGroupObj ? '<button type="button" class="rf-btn" id="rf-ppl-grp-manage" style="height:40px" title="Rename or delete selected folder">' + DOTS_SVG + '<span>Manage Folder</span></button>' : '');

    var groupOpts = function (curSlug) {
      return '<option value=""' + (!curSlug ? ' selected' : '') + '>Unassigned</option>' +
        state.peopleGroups.map(function (g) {
          var gs = String(g.slug || '').toLowerCase();
          return '<option value="' + esc(gs) + '"' + (curSlug === gs ? ' selected' : '') + '>' + esc(g.name) + '</option>';
        }).join('');
    };

    body.innerHTML =
      '<div class="rf-section-head"><div><h2>Enrolled People' + (activeGroupObj ? ' — ' + esc(activeGroupObj.name) : state.selectedGroup === 'unassigned' ? ' — Unassigned' : '') + '</h2>' +
      '<p>' + esc(activeGroupObj && activeGroupObj.description ? activeGroupObj.description : (guestMode ? 'Browse enrolled identities by group folder or keyword (read-only).' : 'Organize enrolled people into maintainable group folders. Filter by folder or search by keyword.')) + '</p></div>' +
      (guestMode ? '' : '<div class="rf-head-actions">' +
      '<button type="button" class="rf-btn" id="rf-add-group-btn">' + RF_ICONS.folderPlus + '<span>New Folder</span></button>' +
      '<button type="button" class="rf-btn rf-btn-primary" id="rf-add-person-btn">' + RF_ICONS.plus + '<span>Add Person</span></button>' +
      '</div>') + '</div>' +
      '<div class="rf-toolbar rf-toolbar-wrap">' +
      folderDropdownHtml +
      '<div class="rf-search-wrap">' +
      '<span class="rf-search-ico">' + RF_ICONS.search + '</span>' +
      '<input class="rf-search-input" id="rf-ppl-search" type="search" placeholder="Search enrolled people in this folder…" value="' + esc(state.search) + '"/>' +
      '</div>' +
      '</div>' +
      '<div class="rf-grid">' +
      (list.length ? list.map(function (p) {
        var img = p.images && p.images[0]
          ? '<img class="rf-thumb" data-rf-zoom-p="' + esc(p.slug) + '" style="cursor:pointer" title="Click to inspect photo and details" src="' + esc(apiUrl(p.images[0].url)) + '" alt="' + esc(p.identity) + '"/>'
          : '<div class="rf-thumb">' + RF_ICONS.userLg + '</div>';
        var curGs = personGroupSlug(p);
        var revCnt = Number(p.revision_count || 0);
        var footerHtml = guestMode
          ? '<div class="rf-card-footer">' +
            '<span class="rf-card-folder-pill" title="Group folder">' + esc(p.group || 'Unassigned') + '</span>' +
            '<div class="rf-card-footer-right"><button type="button" class="rf-view-link" data-rf-view-p="' + esc(p.slug) + '">' + EYE_SVG + '<span>View Details</span></button></div>' +
            '</div>'
          : '<div class="rf-card-footer">' +
            '<select class="rf-move-sel" data-rf-move-p="' + esc(p.slug) + '" title="Change group folder">' + groupOpts(curGs) + '</select>' +
            '<div class="rf-card-footer-right"><button type="button" class="rf-btn rf-card-menu-btn" data-rf-menu-p="' + esc(p.slug) + '" title="Actions (View, Edit, Delete)" aria-label="Person actions">' + DOTS_SVG + '</button></div>' +
            '</div>';
        return '<article class="rf-card">' + img + '<div class="rf-card-body">' +
          '<h3 class="rf-card-title-link" data-rf-view-p="' + esc(p.slug) + '" role="button" tabindex="0" title="View details: ' + esc(p.identity) + '">' + esc(p.identity) + '</h3>' +
          '<p class="rf-desc">' + esc(p.notes || p.address || p.description || 'No notes') + '</p>' +
          '<div class="rf-meta"><span>' + Number(p.vector_count || 0) + ' vector(s) · ' + (p.images ? p.images.length : 0) + ' photo(s)</span>' +
          (!guestMode && revCnt > 0 ? '<span class="rf-badge">' + revCnt + ' revision' + (revCnt === 1 ? '' : 's') + '</span>' : '') + '</div>' +
          footerHtml + '</div></article>';
      }).join('') : '<div class="rf-empty"><strong>No matching people</strong><span>' + (guestMode ? 'No enrolled people match your filter.' : 'Move someone into this folder or click Add Person.') + '</span></div>') +
      '</div>';

    var addGrpBtn = document.getElementById('rf-add-group-btn');
    if (addGrpBtn) addGrpBtn.onclick = function () { openGroupModal('people', null); };
    var addPplBtn = document.getElementById('rf-add-person-btn');
    if (addPplBtn) addPplBtn.onclick = function () { openPersonModal(null); };
    body.querySelectorAll('[data-rf-zoom-p]').forEach(function (imgEl) {
      imgEl.onclick = function () {
        var p = state.profiles.find(function (x) { return x.slug === imgEl.getAttribute('data-rf-zoom-p'); });
        var items = personViewerItems(p);
        if (items.length) openViewer(items[0].src, { gallery: items, index: 0 });
      };
    });
    bindViewTriggers(body, 'data-rf-view-p', function (slug) {
      var p = state.profiles.find(function (x) { return x.slug === slug; });
      if (p) openGuestPersonModal(p);
    });
    document.getElementById('rf-ppl-grp-sel').onchange = function (e) {
      state.selectedGroup = e.target.value;
      if (state.selectedGroup !== 'all' && state.selectedGroup !== 'unassigned') {
        var grpObj = state.peopleGroups.find(function (x) { return String(x.slug || '').toLowerCase() === state.selectedGroup; });
        trackUserPref({ event_type: 'filter_folder', group_folder: grpObj ? grpObj.name : state.selectedGroup });
      }
      renderPeople(body);
    };
    var managePplGrp = document.getElementById('rf-ppl-grp-manage');
    if (managePplGrp && activeGroupObj) {
      managePplGrp.onclick = function (ev) {
        ev.stopPropagation();
        var gs = String(activeGroupObj.slug || '').toLowerCase();
        var memberCnt = state.profiles.filter(function (p) { return personGroupSlug(p) === gs; }).length;
        openFolderMenu(managePplGrp, {
          onRename: function () { openGroupModal('people', activeGroupObj); },
          onDelete: function () {
            openConfirmModal({
              title: 'Delete Group Folder "' + activeGroupObj.name + '"?',
              message: 'This removes the "' + activeGroupObj.name + '" folder. The ' + memberCnt + ' enrolled ' + (memberCnt === 1 ? 'person' : 'people') + ' inside will NOT be deleted — they will move safely to Unassigned.',
              confirmLabel: 'Delete Folder',
              onConfirm: async function () {
                var r = await api('/admin/api/people-groups/' + encodeURIComponent(activeGroupObj.slug), { method: 'DELETE' });
                if (r.ok) {
                  state.selectedGroup = 'all';
                  toast('Deleted folder "' + activeGroupObj.name + '"');
                  await refreshAll(false);
                } else toast((r.data && r.data.reason) || 'Delete failed', false);
              }
            });
          }
        });
      };
    }
    document.getElementById('rf-ppl-search').oninput = function (e) {
      var pos = e.target.selectionStart;
      state.search = e.target.value;
      trackSearchDebounced('profile', state.search);
      renderPeople(body);
      restoreFocus('rf-ppl-search', pos);
    };
    body.querySelectorAll('[data-rf-rev-p]').forEach(function (b) {
      b.onclick = function () {
        var slug = b.getAttribute('data-rf-rev-p');
        var p = state.profiles.find(function (x) { return x.slug === slug; });
        openRevisionsModal('profile', slug, p ? p.identity : slug);
      };
    });
    body.querySelectorAll('[data-rf-move-p]').forEach(function (sel) {
      sel.onchange = async function () {
        var slug = sel.getAttribute('data-rf-move-p');
        var nextGrp = sel.value;
        var r = await api('/admin/api/profiles/' + encodeURIComponent(slug), {
          method: 'PATCH',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ group_slug: nextGrp })
        });
        if (r.ok) {
          toast(nextGrp ? 'Moved to folder' : 'Moved to Unassigned');
          await refreshAll(false);
        } else {
          toast((r.data && r.data.reason) || 'Move failed', false);
          renderPeople(body);
        }
      };
    });
    body.querySelectorAll('[data-rf-menu-p]').forEach(function (btn) {
      btn.onclick = function (ev) {
        ev.stopPropagation();
        var p = state.profiles.find(function (x) { return x.slug === btn.getAttribute('data-rf-menu-p'); });
        if (!p) return;
        var revCnt = Number(p.revision_count || 0);
        var vc = Number(p.vector_count || 0);
        var ic = p.images ? p.images.length : 0;
        var items = [
          { label: 'View Details', icon: EYE_SVG, onClick: function () { openGuestPersonModal(p); } },
          { label: 'Edit Person', icon: EDIT_SVG, onClick: function () { openPersonModal(p); } }
        ];
        if (revCnt > 0) {
          items.push({ label: 'View Changes (' + revCnt + ')', icon: RF_ICONS.clock, onClick: function () { openRevisionsModal('profile', p.slug, p.identity); } });
        }
        items.push({ divider: true });
        items.push({
          label: 'Delete Person',
          icon: TRASH_SVG,
          danger: true,
          onClick: function () {
            openConfirmModal({
              title: 'Delete "' + p.identity + '"?',
              message: 'Delete ' + p.identity + ' and their ' + vc + ' vector(s) and ' + ic + ' photo(s)? This cannot be undone.',
              confirmLabel: 'Delete Person',
              onConfirm: async function () {
                var r = await api('/admin/api/profiles/' + encodeURIComponent(p.slug), { method: 'DELETE' });
                if (r.ok) { toast('Deleted ' + p.identity); await refreshAll(false); }
                else toast((r.data && r.data.reason) || 'Delete failed', false);
              }
            });
          }
        });
        openCardActionMenu(btn, items);
      };
    });
  }

  function openGroupModal(kind, group) {
    var isDoc = kind === 'document';
    var isLoc = kind === 'location';
    var endpoint = isDoc
      ? '/admin/api/document-groups'
      : isLoc
        ? '/admin/api/location-groups'
        : '/admin/api/people-groups';
    var placeholder = isDoc
      ? 'e.g. Historical Manuscripts, Official Records, Treaties, Letters'
      : isLoc
        ? 'e.g. Arkib Negara Malaysia, Historical Landmarks, State Branches'
        : 'e.g. Staff, External Entity, VIP Guests, Researchers';
    var newTitle = isDoc
      ? 'New Document Group Folder'
      : isLoc
        ? 'New Location Group Folder'
        : 'New People Group Folder';
    var wrap = document.createElement('div');
    wrap.className = 'rf-modal-backdrop';
    wrap.innerHTML =
      '<div class="rf-modal" style="width:min(520px,100%)"><h2>' + (group ? 'Rename Group Folder' : newTitle) + '</h2>' +
      '<form id="rf-g-form" novalidate><div class="rf-form-grid">' +
      '<div class="rf-field arkib-field full"><label class="arkib-label" for="rf-g-name">Group Folder Name</label><input class="rf-input arkib-input" id="rf-g-name" required placeholder="' + placeholder + '" value="' + esc(group ? group.name || '' : '') + '"/></div>' +
      '<div class="rf-field arkib-field full"><label class="arkib-label" for="rf-g-desc">Description</label><textarea class="rf-textarea arkib-input" id="rf-g-desc" placeholder="Optional description of what belongs in this folder…">' + esc(group ? group.description || '' : '') + '</textarea></div>' +
      '</div><div class="rf-actions" style="justify-content:flex-end;margin-top:16px">' +
      '<button type="button" class="rf-btn" id="rf-g-cancel">Cancel</button>' +
      '<button type="submit" class="rf-btn rf-btn-primary">' + (group ? 'Save Rename' : 'Create Folder') + '</button>' +
      '</div></form></div>';
    document.body.appendChild(wrap);
    wrap.onclick = function (e) { if (e.target === wrap) wrap.remove(); };
    document.getElementById('rf-g-cancel').onclick = function () { wrap.remove(); };
    document.getElementById('rf-g-form').onsubmit = async function (ev) {
      ev.preventDefault();
      var gForm = ev.target;
      clearFormErrors(gForm);
      var nameEl = document.getElementById('rf-g-name');
      var name = nameEl.value.trim();
      var description = document.getElementById('rf-g-desc').value.trim();
      if (!name) {
        setFieldError(nameEl, 'Group folder name is required.');
        nameEl.focus();
        return;
      }
      var r = await api(group ? endpoint + '/' + encodeURIComponent(group.slug) : endpoint, {
        method: group ? 'PATCH' : 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name: name, description: description })
      });
      if (r.ok) {
        if (group && r.data && r.data.group) {
          var nextSlug = String(r.data.group.slug || '').toLowerCase();
          var oldSlug = String(group.slug || '').toLowerCase();
          if (isDoc && state.selectedDocGroup === oldSlug) state.selectedDocGroup = nextSlug;
          if (isLoc && state.selectedLocGroup === oldSlug) state.selectedLocGroup = nextSlug;
          if (!isDoc && !isLoc && state.selectedGroup === oldSlug) state.selectedGroup = nextSlug;
        }
        wrap.remove();
        toast(group ? 'Renamed group folder to "' + name + '"' : 'Created group folder "' + name + '"');
        await refreshAll(false);
      } else {
        setFieldError(nameEl, (r.data && r.data.reason) || 'Could not save group folder.');
        nameEl.focus();
      }
    };
  }

  function openPersonModal(profile) {
    state.editingProfile = profile;
    state.selectedPhoto = null;
    var wrap = document.createElement('div');
    wrap.className = 'rf-modal-backdrop';
    var pubRows = [], privRows = [];
    if (profile && profile.other_details && typeof profile.other_details === 'object') {
      Object.keys(profile.other_details).forEach(function (k) {
        var v = profile.other_details[k];
        var val = v && typeof v === 'object' ? (v.value || '') : String(v || '');
        var vis = v && typeof v === 'object' ? (v.visibility || 'public') : 'public';
        (vis === 'private' ? privRows : pubRows).push([k, val]);
      });
    }
    var rowHtml = function (k, v, vis) {
      return '<div class="rf-kv-row" data-vis="' + vis + '">' +
        '<input class="rf-input rf-kv-k" style="padding:6px 8px;font-size:.8rem" placeholder="Field" value="' + esc(k) + '"/>' +
        '<input class="rf-input rf-kv-v" style="padding:6px 8px;font-size:.8rem" placeholder="Value" value="' + esc(v) + '"/>' +
        '<button type="button" class="rf-btn rf-btn-sm rf-kv-swap" title="Toggle public/private">⇄</button>' +
        '<button type="button" class="rf-icon-del rf-kv-rm" title="Delete detail">' + TRASH_SVG + '</button></div>';
    };

    var defaultGrp = profile ? personGroupSlug(profile) : (state.selectedGroup !== 'all' && state.selectedGroup !== 'unassigned' ? state.selectedGroup : '');
    var grpSelectHtml =
      '<option value=""' + (!defaultGrp ? ' selected' : '') + '>Unassigned</option>' +
      state.peopleGroups.map(function (g) {
        var gs = String(g.slug || '').toLowerCase();
        return '<option value="' + esc(gs) + '"' + (defaultGrp === gs ? ' selected' : '') + '>' + esc(g.name) + '</option>';
      }).join('');

    var photoCount = (profile && Array.isArray(profile.images)) ? profile.images.length : 0;
    wrap.innerHTML =
      '<div class="rf-modal"><h2>' + (profile ? 'Edit Person — ' + esc(profile.identity) : 'Add Enrolled Person') + '</h2>' +
      (profile ? (
        '<div class="rf-modal-tabs" role="tablist">' +
        '<button type="button" class="rf-modal-tab is-active" data-rf-ptab="details" role="tab" aria-selected="true">Profile Details</button>' +
        '<button type="button" class="rf-modal-tab" data-rf-ptab="photos" role="tab" aria-selected="false">Photos &amp; AI Tags (' + photoCount + ')</button>' +
        '</div>'
      ) : '') +
      '<form id="rf-p-form" novalidate>' +
      '<div id="rf-ptab-details">' +
      '<div class="rf-form-grid">' +
      '<div class="rf-field arkib-field"><label class="arkib-label" for="rf-p-name">Name</label><input class="rf-input arkib-input" id="rf-p-name" placeholder="Full name" required value="' + esc(profile ? profile.identity : '') + '"/></div>' +
      '<div class="rf-field arkib-field"><label class="arkib-label" for="rf-p-group">Group Folder</label><select class="rf-select arkib-input" id="rf-p-group">' + grpSelectHtml + '</select></div>' +
      '<div class="rf-field arkib-field full"><label class="arkib-label" for="rf-p-vis">Guest Visibility</label><select class="rf-select arkib-input" id="rf-p-vis">' +
      '<option value="restricted"' + ((!profile || profile.guest_visibility !== 'public_archive') ? ' selected' : '') + '>Restricted — Staff Only (Terhad — Kakitangan Sahaja)</option>' +
      '<option value="public_archive"' + ((profile && profile.guest_visibility === 'public_archive') ? ' selected' : '') + '>Public Archive — Guest Allowed (Arkib Awam — Carian Tetamu Dibenarkan)</option>' +
      '</select></div>' +
      (profile && Array.isArray(profile.images) && profile.images.length ? (
        '<div class="rf-field arkib-field full"><label class="arkib-label" for="rf-p-primary">Primary / Public Portrait</label><select class="rf-select arkib-input" id="rf-p-primary">' +
        '<option value=""' + (!profile.primary_photo ? ' selected' : '') + '>Auto (First Stored Photo)</option>' +
        profile.images.map(function (im) {
          return '<option value="' + esc(im.filename) + '"' + (profile.primary_photo === im.filename ? ' selected' : '') + '>' + esc(im.filename) + '</option>';
        }).join('') +
        '</select></div>'
      ) : '') +
      (!profile ? '<div class="rf-field arkib-field full"><label class="arkib-label" for="rf-p-img">Face Photo (required)</label><input class="rf-input arkib-input" id="rf-p-img" type="file" accept=".jpg,.jpeg,.png,.webp,.bmp" required/></div>' : '') +
      '<div class="rf-field full"><label>Address</label><input class="rf-input" id="rf-p-addr" value="' + esc(profile ? profile.address || '' : '') + '"/></div>' +
      '<div class="rf-field full"><label>Notes</label><textarea class="rf-textarea" id="rf-p-notes">' + esc(profile ? profile.notes || '' : '') + '</textarea></div>' +
      '<div class="rf-field full"><label>Custom Details (Public shown in chat · Private Admin-only)</label>' +
      '<div class="rf-kv-split">' +
      '<div class="rf-kv-col"><div style="display:flex;justify-content:space-between;align-items:center"><b style="font-size:.78rem;display:inline-flex;align-items:center;gap:5px">' + RF_ICONS.globe + '<span>Public Data</span></b><button type="button" class="rf-btn rf-btn-ok rf-btn-sm" id="rf-add-pub">' + RF_ICONS.plus + '<span>Add</span></button></div><div id="rf-pub-list">' + pubRows.map(function (r) { return rowHtml(r[0], r[1], 'public'); }).join('') + '</div></div>' +
      '<div class="rf-kv-col"><div style="display:flex;justify-content:space-between;align-items:center"><b style="font-size:.78rem;display:inline-flex;align-items:center;gap:5px">' + RF_ICONS.lock + '<span>Private Data</span></b><button type="button" class="rf-btn rf-btn-danger rf-btn-sm" id="rf-add-priv">' + RF_ICONS.plus + '<span>Add</span></button></div><div id="rf-priv-list">' + privRows.map(function (r) { return rowHtml(r[0], r[1], 'private'); }).join('') + '</div></div>' +
      '</div></div></div>' +
      '<div class="rf-actions" style="justify-content:flex-end;margin-top:18px">' +
      '<button type="button" class="rf-btn" id="rf-p-cancel">Cancel</button>' +
      '<button type="submit" class="rf-btn rf-btn-primary" id="rf-p-save">Save Profile</button>' +
      '</div></div>' +
      (profile ? (
        '<div id="rf-ptab-photos" style="display:none">' +
        '<div class="rf-field full"><div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;margin-bottom:8px"><label style="margin:0">Stored Photos (click a photo to edit tags &amp; details; hover for × delete)</label><button type="button" class="rf-btn rf-btn-sm" id="rf-p-autotag-all" title="Auto-tag all untagged photos with local Vision AI">' + RF_ICONS.sparkles + '<span>Auto-Tag All</span></button></div><div class="rf-gallery" id="rf-p-gal"></div>' +
        '<div id="rf-photo-meta" class="rf-box" style="display:none;margin-top:10px"></div>' +
        '<div style="margin-top:10px"><label class="arkib-label" for="rf-p-addimg" style="display:block;margin-bottom:4px">Add Reference Photo</label><input class="rf-input" id="rf-p-addimg" type="file" accept=".jpg,.jpeg,.png,.webp,.bmp"/></div></div>' +
        '<div class="rf-actions" style="justify-content:flex-end;margin-top:14px">' +
        '<button type="button" class="rf-btn" id="rf-p-done-photos">Done</button>' +
        '</div></div>'
      ) : '') +
      '</form></div>';

    document.body.appendChild(wrap);
    wrap.addEventListener('click', function (e) { if (e.target === wrap) wrap.remove(); });
    document.getElementById('rf-p-cancel').addEventListener('click', function () { wrap.remove(); });
    var donePhotosBtn = document.getElementById('rf-p-done-photos');
    if (donePhotosBtn) donePhotosBtn.addEventListener('click', function () { wrap.remove(); });
    wrap.querySelectorAll('[data-rf-ptab]').forEach(function (tabBtn) {
      tabBtn.onclick = function () {
        var target = tabBtn.getAttribute('data-rf-ptab');
        wrap.querySelectorAll('[data-rf-ptab]').forEach(function (b) {
          var on = b.getAttribute('data-rf-ptab') === target;
          b.classList.toggle('is-active', on);
          b.setAttribute('aria-selected', on ? 'true' : 'false');
        });
        var dPane = document.getElementById('rf-ptab-details');
        var pPane = document.getElementById('rf-ptab-photos');
        if (dPane) dPane.style.display = target === 'details' ? '' : 'none';
        if (pPane) pPane.style.display = target === 'photos' ? '' : 'none';
      };
    });

    function bindKvEvents(container) {
      container.querySelectorAll('.rf-kv-rm').forEach(function (b) {
        b.onclick = function () { b.closest('.rf-kv-row').remove(); };
      });
      container.querySelectorAll('.rf-kv-swap').forEach(function (b) {
        b.onclick = function () {
          var row = b.closest('.rf-kv-row');
          var next = row.getAttribute('data-vis') === 'public' ? 'private' : 'public';
          row.setAttribute('data-vis', next);
          document.getElementById(next === 'public' ? 'rf-pub-list' : 'rf-priv-list').appendChild(row);
        };
      });
    }
    bindKvEvents(wrap);
    document.getElementById('rf-add-pub').onclick = function () {
      var list = document.getElementById('rf-pub-list');
      list.insertAdjacentHTML('beforeend', rowHtml('', '', 'public'));
      bindKvEvents(list);
    };
    document.getElementById('rf-add-priv').onclick = function () {
      var list = document.getElementById('rf-priv-list');
      list.insertAdjacentHTML('beforeend', rowHtml('', '', 'private'));
      bindKvEvents(list);
    };

    function renderGal(cur) {
      var gal = document.getElementById('rf-p-gal');
      if (!gal) return;
      var imgs = cur.images || [];
      gal.innerHTML = imgs.length ? imgs.map(function (im) {
        return '<div class="rf-tile' + (state.selectedPhoto === im.filename ? ' selected' : '') + '" data-fn="' + esc(im.filename) + '">' +
          '<img src="' + esc(apiUrl(im.url)) + '" alt="' + esc(im.filename) + '"/>' +
          '<button type="button" class="rf-tile-del" data-del="' + esc(im.filename) + '" title="Delete photo">' + TRASH_SVG + '</button></div>';
      }).join('') : '<div style="font-size:.78rem;color:rgb(var(--text-secondary));padding:10px">No stored photos yet.</div>';

      gal.querySelectorAll('.rf-tile').forEach(function (t) {
        t.onclick = function (e) {
          if (e.target.classList.contains('rf-tile-del')) return;
          var fn = t.getAttribute('data-fn');
          var im = (cur.images || []).find(function (x) { return x.filename === fn; });
          if (!im) return;
          state.selectedPhoto = fn;
          renderGal(cur);
          var box = document.getElementById('rf-photo-meta');
          box.style.display = 'block';
          box.innerHTML =
            '<div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:8px;margin-bottom:10px"><b>Photo: ' + esc(fn) + '</b>' +
            '<div style="display:flex;gap:6px;flex-wrap:wrap;align-items:center">' +
            '<button type="button" class="rf-btn rf-btn-sm" id="rf-pm-autotag-btn" title="Generate visual tags &amp; archival captions with local Vision AI">' + RF_ICONS.sparkles + '<span>Auto-Tag with AI</span></button>' +
            '<button type="button" class="rf-btn rf-btn-sm" id="rf-pm-zoom">' + RF_ICONS.search + '<span>Enlarge</span></button>' +
            '</div></div>' +
            '<div class="rf-form-grid">' +
            '<div class="rf-field arkib-field full"><label class="arkib-label" for="rf-pm-tags">Visual Tags (comma-separated, e.g. songkok, green_shirt, batik)</label>' +
            '<input class="rf-input arkib-input" id="rf-pm-tags" placeholder="e.g. male, portrait, songkok, green_shirt, batik" value="' + esc(Array.isArray(im.tags) ? im.tags.join(', ') : '') + '"/></div>' +
            '<div class="rf-field arkib-field"><label class="arkib-label" for="rf-pm-cap-ms">Caption (BM · DBP)</label><input class="rf-input arkib-input" id="rf-pm-cap-ms" placeholder="Keterangan ringkas Bahasa Melayu…" value="' + esc(im.caption_ms || '') + '"/></div>' +
            '<div class="rf-field arkib-field"><label class="arkib-label" for="rf-pm-cap-en">Caption (EN)</label><input class="rf-input arkib-input" id="rf-pm-cap-en" placeholder="Concise English caption…" value="' + esc(im.caption_en || '') + '"/></div>' +
            '<div class="rf-inline-check full"><input type="checkbox" id="rf-pm-guest-vis"' + (im.guest_visible ? ' checked' : '') + '/><label for="rf-pm-guest-vis">Guest Visible — allow this photo in Guest public-archive tag searches when profile is Public Archive</label></div>' +
            '<div class="rf-field arkib-field full"><label class="arkib-label" for="rf-pm-desc">Description</label>' +
            '<input class="rf-input arkib-input" id="rf-pm-desc" placeholder="Optional archival description…" value="' + esc(im.description || '') + '"/></div>' +
            '<div class="rf-field arkib-field"><label class="arkib-label" for="rf-pm-by">Photograph by</label><input class="rf-input arkib-input" id="rf-pm-by" value="' + esc(im.photograph_by || '') + '"/></div>' +
            '<div class="rf-field arkib-field"><label class="arkib-label" for="rf-pm-loc">Location</label><input class="rf-input arkib-input" id="rf-pm-loc" value="' + esc(im.location || '') + '"/></div>' +
            '<div class="rf-field arkib-field"><label class="arkib-label" for="rf-pm-date">Date</label><input class="rf-input arkib-input" id="rf-pm-date" type="date" value="' + esc(im.date || '') + '"/></div>' +
            '<div class="rf-field arkib-field"><label class="arkib-label" for="rf-pm-time">Time</label><input class="rf-input arkib-input" id="rf-pm-time" type="time" value="' + esc(im.time || '') + '"/></div>' +
            '</div>' +
            '<div class="rf-pm-save-row">' +
            '<div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">' +
            '<button type="button" class="rf-btn rf-btn-ok rf-btn-sm" id="rf-pm-save">Save photo details</button>' +
            '<span id="rf-pm-saved-badge" class="rf-saved-badge" style="display:none">' + RF_ICONS.check + '<span>Saved</span></span>' +
            '</div>' +
            '<span class="rf-pm-helper">Saves changes for this photo only.</span>' +
            '</div>';

          var autoTagBtn = document.getElementById('rf-pm-autotag-btn');
          if (autoTagBtn) {
            autoTagBtn.onclick = async function () {
              autoTagBtn.disabled = true;
              var origHtml = autoTagBtn.innerHTML;
              autoTagBtn.innerHTML = RF_ICONS.sparkles + '<span>Tagging…</span>';
              try {
                var tr = await api('/admin/api/profile/photo-tags', {
                  method: 'POST',
                  headers: { 'Content-Type': 'application/json' },
                  body: JSON.stringify({ slug: cur.slug, filename: fn })
                });
                if (state.selectedPhoto !== fn) return;
                if (tr.ok && tr.data && Array.isArray(tr.data.tagged) && tr.data.tagged.length) {
                  var item = tr.data.tagged[0];
                  var tagsEl = document.getElementById('rf-pm-tags');
                  var capMsEl = document.getElementById('rf-pm-cap-ms');
                  var capEnEl = document.getElementById('rf-pm-cap-en');
                  var descEl = document.getElementById('rf-pm-desc');
                  if (tagsEl && Array.isArray(item.tags)) tagsEl.value = item.tags.join(', ');
                  if (capMsEl && item.caption_ms) capMsEl.value = item.caption_ms;
                  if (capEnEl && item.caption_en) capEnEl.value = item.caption_en;
                  if (descEl && isMissingDescription(descEl.value) && (item.caption_en || item.caption_ms)) {
                    descEl.value = item.caption_en || item.caption_ms;
                  }
                  if (tr.data.profile) cur = tr.data.profile;
                  var sb = document.getElementById('rf-pm-saved-badge');
                  if (sb) sb.style.display = 'inline-flex';
                  toast('AI tags & captions generated (' + (item.tags ? item.tags.length : 0) + ' tags)');
                  refreshAll(false);
                } else {
                  var warnMsg = (tr.data && tr.data.warnings && tr.data.warnings[0]) || (tr.data && tr.data.reason) || 'Ollama vision auto-tagging unavailable — you can still enter tags manually.';
                  toast(warnMsg, false);
                }
              } catch (err) {
                toast('Auto-Tag failed (you can enter tags manually): ' + err.message, false);
              } finally {
                autoTagBtn.disabled = false;
                autoTagBtn.innerHTML = origHtml;
              }
            };
          }

          document.getElementById('rf-pm-zoom').onclick = function () {
            openViewer(apiUrl(im.url), {
              title: cur.identity || 'Person Photo',
              subtitle: cur.group || 'Unassigned',
              filename: im.filename || '',
              description: (document.getElementById('rf-pm-desc') || {}).value || im.description || '',
              photograph_by: (document.getElementById('rf-pm-by') || {}).value || im.photograph_by || '',
              location: (document.getElementById('rf-pm-loc') || {}).value || im.location || '',
              date: (document.getElementById('rf-pm-date') || {}).value || im.date || '',
              time: (document.getElementById('rf-pm-time') || {}).value || im.time || ''
            });
          };
          document.getElementById('rf-pm-save').onclick = async function () {
            var savePhotoBtn = document.getElementById('rf-pm-save');
            if (savePhotoBtn) savePhotoBtn.disabled = true;
            try {
              var r = await api('/admin/api/profiles/' + encodeURIComponent(cur.slug) + '/images/' + encodeURIComponent(fn), {
                method: 'PATCH',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({
                  description: document.getElementById('rf-pm-desc').value,
                  photograph_by: document.getElementById('rf-pm-by').value,
                  location: document.getElementById('rf-pm-loc').value,
                  date: document.getElementById('rf-pm-date').value,
                  time: document.getElementById('rf-pm-time').value,
                  tags: (document.getElementById('rf-pm-tags') ? document.getElementById('rf-pm-tags').value : ''),
                  caption_ms: (document.getElementById('rf-pm-cap-ms') ? document.getElementById('rf-pm-cap-ms').value : ''),
                  caption_en: (document.getElementById('rf-pm-cap-en') ? document.getElementById('rf-pm-cap-en').value : ''),
                  guest_visible: !!(document.getElementById('rf-pm-guest-vis') && document.getElementById('rf-pm-guest-vis').checked)
                })
              });
              if (r.ok && r.data.profile) {
                cur = r.data.profile;
                var sb = document.getElementById('rf-pm-saved-badge');
                if (sb) sb.style.display = 'inline-flex';
                toast('Photo details saved');
                refreshAll(false);
              } else toast((r.data && r.data.reason) || 'Save failed', false);
            } finally {
              if (savePhotoBtn) savePhotoBtn.disabled = false;
            }
          };
        };
      });
      gal.querySelectorAll('.rf-tile-del').forEach(function (d) {
        d.onclick = function (e) {
          e.stopPropagation();
          var fn = d.getAttribute('data-del');
          openConfirmModal({
            title: 'Delete Photo?',
            message: 'Delete photo "' + fn + '" from ' + cur.identity + '? This cannot be undone.',
            confirmLabel: 'Delete Photo',
            onConfirm: async function () {
              var r = await api('/admin/api/profiles/' + encodeURIComponent(cur.slug) + '/images/' + encodeURIComponent(fn), { method: 'DELETE' });
              if (r.ok && r.data.profile) {
                cur = r.data.profile;
                renderGal(cur);
                toast('Photo deleted');
                refreshAll(false);
              } else toast((r.data && r.data.reason) || 'Delete failed', false);
            }
          });
        };
      });
    }

    if (profile) {
      renderGal(profile);
      var autoTagAllBtn = document.getElementById('rf-p-autotag-all');
      if (autoTagAllBtn) {
        autoTagAllBtn.onclick = async function () {
          autoTagAllBtn.disabled = true;
          var origHtml = autoTagAllBtn.innerHTML;
          autoTagAllBtn.innerHTML = RF_ICONS.sparkles + '<span>Tagging all…</span>';
          try {
            var tr = await api('/admin/api/profile/photo-tags', {
              method: 'POST',
              headers: { 'Content-Type': 'application/json' },
              body: JSON.stringify({ slug: profile.slug, filename: 'all' })
            });
            if (tr.ok && tr.data && tr.data.profile) {
              profile = tr.data.profile;
              renderGal(profile);
              var nTagged = Array.isArray(tr.data.tagged) ? tr.data.tagged.length : 0;
              var warns = Array.isArray(tr.data.warnings) ? tr.data.warnings : [];
              if (nTagged > 0) {
                toast('Auto-tagged ' + nTagged + ' photo(s)' + (warns.length ? ' (' + warns.length + ' warning(s))' : ''));
              } else if (warns.length) {
                toast(warns[0], false);
              } else {
                toast('All photos already have tags');
              }
              refreshAll(false);
            } else {
              toast((tr.data && tr.data.reason) || 'Auto-Tag All failed (Ollama may be offline)', false);
            }
          } catch (err) {
            toast('Auto-Tag All error: ' + err.message, false);
          } finally {
            autoTagAllBtn.disabled = false;
            autoTagAllBtn.innerHTML = origHtml;
          }
        };
      }
      document.getElementById('rf-p-addimg').onchange = async function (e) {
        if (!e.target.files[0]) return;
        var fd = new FormData();
        fd.append('image', e.target.files[0]);
        var r = await api('/admin/api/profiles/' + encodeURIComponent(profile.slug) + '/images', { method: 'POST', body: fd });
        e.target.value = '';
        if (r.ok && r.data.profile) {
          profile = r.data.profile;
          renderGal(profile);
          toast('Photo added');
          refreshAll(false);
        } else toast(r.data.reason || 'Upload failed', false);
      };
    }

    document.getElementById('rf-p-form').onsubmit = async function (ev) {
      ev.preventDefault();
      var pForm = ev.target;
      clearFormErrors(pForm);
      var nameEl = document.getElementById('rf-p-name');
      var imgEl = document.getElementById('rf-p-img');
      var hasErr = false;
      if (!nameEl.value.trim()) {
        setFieldError(nameEl, 'Person name is required.');
        hasErr = true;
      }
      if (!profile && imgEl && (!imgEl.files || !imgEl.files[0])) {
        setFieldError(imgEl, 'Please choose a face photo to enroll.');
        hasErr = true;
      }
      if (hasErr) {
        (nameEl.value.trim() ? imgEl : nameEl).focus();
        return;
      }
      var other = {};
      wrap.querySelectorAll('.rf-kv-row').forEach(function (row) {
        var k = row.querySelector('.rf-kv-k').value.trim();
        var v = row.querySelector('.rf-kv-v').value.trim();
        if (k) other[k] = { value: v, visibility: row.getAttribute('data-vis') || 'public' };
      });
      var saveBtn = document.getElementById('rf-p-save');
      saveBtn.disabled = true;
      try {
        var r;
        if (profile) {
          r = await api('/admin/api/profiles/' + encodeURIComponent(profile.slug), {
            method: 'PATCH',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
              identity: document.getElementById('rf-p-name').value,
              group_slug: document.getElementById('rf-p-group').value,
              guest_visibility: document.getElementById('rf-p-vis').value,
              primary_photo: document.getElementById('rf-p-primary') ? document.getElementById('rf-p-primary').value : undefined,
              address: document.getElementById('rf-p-addr').value,
              notes: document.getElementById('rf-p-notes').value,
              other_details: other
            })
          });
        } else {
          var fd = new FormData();
          fd.append('identity', document.getElementById('rf-p-name').value);
          fd.append('group_slug', document.getElementById('rf-p-group').value);
          fd.append('guest_visibility', document.getElementById('rf-p-vis').value);
          fd.append('address', document.getElementById('rf-p-addr').value);
          fd.append('notes', document.getElementById('rf-p-notes').value);
          if (Object.keys(other).length) fd.append('other_details', JSON.stringify(other));
          fd.append('image', document.getElementById('rf-p-img').files[0]);
          r = await api('/admin/api/profiles', { method: 'POST', body: fd });
        }
        if (!r.ok) throw new Error((r.data && r.data.reason) || 'Could not save');
        wrap.remove();
        toast(profile ? 'Profile updated' : 'Person enrolled');
        await refreshAll(false);
      } catch (err) {
        toast('Error: ' + err.message, false);
        saveBtn.disabled = false;
      }
    };
  }

  // ─── Tab 3: Archival Locations (with Maintainable Group Folders) ──────────
  function locGroupSlug(l) {
    return String(l.group_slug || '').trim().toLowerCase();
  }

  function openGuestLocationModal(l) {
    if (!l) return;
    var guestMode = isGuest();
    if (guestMode) trackGuestView('location', l.slug, l.name, l.category || l.group || '');
    var imgs = Array.isArray(l.images) ? l.images : [];
    var viewerItems = locationViewerItems(l);
    var wrap = document.createElement('div');
    wrap.className = 'rf-modal-backdrop';
    wrap.innerHTML =
      '<div class="rf-modal" style="width:min(700px,100%)">' +
      '<div class="rf-modal-head"><div><span class="rf-pill ' + (guestMode ? 'rf-pill-guest' : '') + '" style="margin-bottom:6px;display:inline-flex">' + RF_ICONS.eye + '<span>' + (guestMode ? 'Read-Only Location' : 'Location Details') + '</span></span><h2>' + esc(l.name) + '</h2></div>' +
      '<div style="display:flex;gap:8px">' +
      (guestMode ? '' : '<button type="button" class="rf-btn rf-btn-primary rf-btn-sm" id="rf-gl-edit">' + EDIT_SVG + '<span>Edit</span></button>') +
      '<button type="button" class="rf-btn rf-btn-sm" id="rf-gl-close">' + RF_ICONS.close + '<span>Close</span></button></div></div>' +
      '<div class="rf-guest-kv-grid">' +
      '<div class="rf-guest-kv"><span>Group Folder</span><strong>' + esc(l.group || 'Unassigned') + '</strong></div>' +
      '<div class="rf-guest-kv"><span>Category</span><strong>' + esc(l.category || 'Archival Location') + '</strong></div>' +
      (l.parent_institution ? '<div class="rf-guest-kv"><span>Institution</span><strong>' + esc(l.parent_institution) + '</strong></div>' : '') +
      ((l.building_or_wing || l.floor_or_room) ? '<div class="rf-guest-kv"><span>Building / Room</span><strong>' + esc([l.building_or_wing, l.floor_or_room].filter(Boolean).join(' · ')) + '</strong></div>' : '') +
      (l.address ? '<div class="rf-guest-kv rf-guest-kv-full"><span>Address</span><strong>' + esc(l.address) + '</strong></div>' : '') +
      (l.coordinates ? '<div class="rf-guest-kv"><span>Coordinates</span><strong>' + esc(l.coordinates) + '</strong></div>' : '') +
      '<div class="rf-guest-kv rf-guest-kv-full"><span>Description</span><p style="margin:4px 0 0;white-space:pre-wrap;line-height:1.55">' + esc(l.description || 'No description recorded.') + '</p></div>' +
      (l.historical_significance ? '<div class="rf-guest-kv rf-guest-kv-full"><span>Historical Significance</span><p style="margin:4px 0 0;white-space:pre-wrap;line-height:1.55">' + esc(l.historical_significance) + '</p></div>' : '') +
      '</div>' +
      '<h3 class="rf-guest-sec-head">' + RF_ICONS.image + '<span>Reference Photos (' + imgs.length + ')</span></h3>' +
      (imgs.length
        ? '<div class="rf-guest-gallery">' + imgs.map(function (im, idx) {
            return '<figure class="rf-guest-photo" data-rf-zoom-idx="' + idx + '" title="Click to inspect photo and details">' +
              '<img src="' + esc(apiUrl(im.admin_url)) + '" alt="' + esc(im.filename || l.name) + '"/>' +
              '<figcaption>' + esc(im.filename || '') + '</figcaption>' +
              '</figure>';
          }).join('') + '</div>'
        : '<div class="rf-empty">No reference photos available.</div>') +
      '</div>';
    document.body.appendChild(wrap);
    wrap.onclick = function (e) { if (e.target === wrap) wrap.remove(); };
    wrap.querySelector('#rf-gl-close').onclick = function () { wrap.remove(); };
    var glEdit = wrap.querySelector('#rf-gl-edit');
    if (glEdit) glEdit.onclick = function () { wrap.remove(); openLocationModal(l); };
    wrap.querySelectorAll('[data-rf-zoom-idx]').forEach(function (el) {
      el.onclick = function () {
        var i = Number(el.getAttribute('data-rf-zoom-idx')) || 0;
        openViewer(viewerItems[i].src, { gallery: viewerItems, index: i });
      };
    });
  }

  function renderLocations(body) {
    closeMenus();
    var guestMode = isGuest();
    var q = state.search.toLowerCase();
    var validSlugs = {};
    state.locationGroups.forEach(function (g) { validSlugs[String(g.slug || '').toLowerCase()] = true; });
    if (state.selectedLocGroup !== 'all' && state.selectedLocGroup !== 'unassigned' && !validSlugs[state.selectedLocGroup]) {
      state.selectedLocGroup = 'all';
    }

    var unassignedCnt = state.locations.filter(function (l) { return !locGroupSlug(l); }).length;
    var activeGroupObj = state.locationGroups.find(function (g) { return String(g.slug || '').toLowerCase() === state.selectedLocGroup; });

    var list = state.locations.filter(function (l) {
      var gs = locGroupSlug(l);
      if (state.selectedLocGroup === 'unassigned' && gs) return false;
      if (state.selectedLocGroup !== 'all' && state.selectedLocGroup !== 'unassigned' && gs !== state.selectedLocGroup) return false;
      if (!q) return true;
      var hay = [l.name, l.group, l.category, l.parent_institution, l.building_or_wing, l.floor_or_room, l.address, l.coordinates, l.description, l.historical_significance, l.notes].join(' ').toLowerCase();
      return hay.indexOf(q) !== -1;
    });

    var folderDropdownHtml =
      '<select class="rf-filter-select" id="rf-loc-grp-sel" aria-label="Filter by group folder">' +
      '<option value="all"' + (state.selectedLocGroup === 'all' ? ' selected' : '') + '>Folder: All (' + state.locations.length + ')</option>' +
      state.locationGroups.map(function (g) {
        var gs = String(g.slug || '').toLowerCase();
        var cnt = state.locations.filter(function (l) { return locGroupSlug(l) === gs; }).length;
        return '<option value="' + esc(gs) + '"' + (state.selectedLocGroup === gs ? ' selected' : '') + '>Folder: ' + esc(g.name) + ' (' + cnt + ')</option>';
      }).join('') +
      '<option value="unassigned"' + (state.selectedLocGroup === 'unassigned' ? ' selected' : '') + '>Folder: Unassigned (' + unassignedCnt + ')</option>' +
      '</select>' +
      (!guestMode && activeGroupObj ? '<button type="button" class="rf-btn" id="rf-loc-grp-manage" style="height:40px" title="Rename or delete selected folder">' + DOTS_SVG + '<span>Manage Folder</span></button>' : '');

    var groupOpts = function (curSlug) {
      return '<option value=""' + (!curSlug ? ' selected' : '') + '>Unassigned</option>' +
        state.locationGroups.map(function (g) {
          var gs = String(g.slug || '').toLowerCase();
          return '<option value="' + esc(gs) + '"' + (curSlug === gs ? ' selected' : '') + '>' + esc(g.name) + '</option>';
        }).join('');
    };

    body.innerHTML =
      '<div class="rf-section-head"><div><h2>Archival Locations &amp; Landmarks' + (activeGroupObj ? ' — ' + esc(activeGroupObj.name) : state.selectedLocGroup === 'unassigned' ? ' — Unassigned' : '') + '</h2>' +
      '<p>' + esc(activeGroupObj && activeGroupObj.description ? activeGroupObj.description : (guestMode ? 'Browse archival halls, wings, rooms, and historical landmarks (read-only).' : 'Organize halls, wings, rooms, and buildings into maintainable group folders.')) + '</p></div>' +
      (guestMode ? '' : '<div class="rf-head-actions">' +
      '<button type="button" class="rf-btn" id="rf-add-lgrp-btn">' + RF_ICONS.folderPlus + '<span>New Folder</span></button>' +
      '<button type="button" class="rf-btn rf-btn-primary" id="rf-add-loc-btn">' + RF_ICONS.plus + '<span>Add Location</span></button>' +
      '</div>') + '</div>' +
      '<div class="rf-toolbar rf-toolbar-wrap">' +
      folderDropdownHtml +
      '<div class="rf-search-wrap">' +
      '<span class="rf-search-ico">' + RF_ICONS.search + '</span>' +
      '<input class="rf-search-input" id="rf-loc-search" type="search" placeholder="Search locations by name, wing, hall, or address…" value="' + esc(state.search) + '"/>' +
      '</div>' +
      '</div>' +
      '<div class="rf-grid">' +
      (list.length ? list.map(function (l) {
        var thumb = l.images && l.images[0]
          ? '<img class="rf-thumb" data-rf-zoom-l="' + esc(l.slug) + '" style="cursor:pointer" title="Click to inspect photo and details" src="' + esc(apiUrl(l.images[0].admin_url)) + '" alt="' + esc(l.name) + '"/>'
          : '<div class="rf-thumb">' + RF_ICONS.mapPinLg + '</div>';
        var sub = [l.building_or_wing, l.floor_or_room].filter(Boolean).join(' · ') || l.parent_institution || l.category || 'Archival Location';
        var curGs = locGroupSlug(l);
        var revCnt = Number(l.revision_count || 0);
        var footerHtml = guestMode
          ? '<div class="rf-card-footer">' +
            '<span class="rf-card-folder-pill" title="Group folder">' + esc(l.group || 'Unassigned') + '</span>' +
            '<div class="rf-card-footer-right"><button type="button" class="rf-view-link" data-rf-view-l="' + esc(l.slug) + '">' + EYE_SVG + '<span>View Details</span></button></div>' +
            '</div>'
          : '<div class="rf-card-footer">' +
            '<select class="rf-move-sel" data-rf-move-l="' + esc(l.slug) + '" title="Change group folder">' + groupOpts(curGs) + '</select>' +
            '<div class="rf-card-footer-right"><button type="button" class="rf-btn rf-card-menu-btn" data-rf-menu-l="' + esc(l.slug) + '" title="Actions (View, Edit, Delete)" aria-label="Location actions">' + DOTS_SVG + '</button></div>' +
            '</div>';
        return '<article class="rf-card">' + thumb + '<div class="rf-card-body">' +
          '<h3 class="rf-card-title-link" data-rf-view-l="' + esc(l.slug) + '" role="button" tabindex="0" title="View details: ' + esc(l.name) + '">' + esc(l.name) + '</h3>' +
          '<div class="rf-sub" title="' + esc(sub) + '">' + esc(sub) + '</div>' +
          '<p class="rf-desc">' + esc(l.description || l.historical_significance || 'No description yet.') + '</p>' +
          '<div class="rf-meta"><span>' + (l.image_count || 0) + ' photo(s)' + (l.coordinates ? ' · ' + esc(l.coordinates) : '') + '</span>' +
          (!guestMode && revCnt > 0 ? '<span class="rf-badge">' + revCnt + ' revision' + (revCnt === 1 ? '' : 's') + '</span>' : '') + '</div>' +
          footerHtml + '</div></article>';
      }).join('') : '<div class="rf-empty"><strong>No matching locations</strong><span>' + (guestMode ? 'No archival locations match your filter.' : 'Move a location into this folder or click Add Location.') + '</span></div>') +
      '</div>';

    var addLgrpBtn = document.getElementById('rf-add-lgrp-btn');
    if (addLgrpBtn) addLgrpBtn.onclick = function () { openGroupModal('location', null); };
    var addLocBtn = document.getElementById('rf-add-loc-btn');
    if (addLocBtn) addLocBtn.onclick = function () { openLocationModal(null); };
    body.querySelectorAll('[data-rf-zoom-l]').forEach(function (imgEl) {
      imgEl.onclick = function () {
        var l = state.locations.find(function (x) { return x.slug === imgEl.getAttribute('data-rf-zoom-l'); });
        var items = locationViewerItems(l);
        if (items.length) openViewer(items[0].src, { gallery: items, index: 0 });
      };
    });
    bindViewTriggers(body, 'data-rf-view-l', function (slug) {
      var l = state.locations.find(function (x) { return x.slug === slug; });
      if (l) openGuestLocationModal(l);
    });
    document.getElementById('rf-loc-grp-sel').onchange = function (e) {
      state.selectedLocGroup = e.target.value;
      renderLocations(body);
    };
    var manageLocGrp = document.getElementById('rf-loc-grp-manage');
    if (manageLocGrp && activeGroupObj) {
      manageLocGrp.onclick = function (ev) {
        ev.stopPropagation();
        var gs = String(activeGroupObj.slug || '').toLowerCase();
        var memberCnt = state.locations.filter(function (l) { return locGroupSlug(l) === gs; }).length;
        openFolderMenu(manageLocGrp, {
          onRename: function () { openGroupModal('location', activeGroupObj); },
          onDelete: function () {
            openConfirmModal({
              title: 'Delete Group Folder "' + activeGroupObj.name + '"?',
              message: 'This removes the "' + activeGroupObj.name + '" folder. The ' + memberCnt + ' location' + (memberCnt === 1 ? '' : 's') + ' inside will NOT be deleted — they will move safely to Unassigned.',
              confirmLabel: 'Delete Folder',
              onConfirm: async function () {
                var r = await api('/admin/api/location-groups/' + encodeURIComponent(activeGroupObj.slug), { method: 'DELETE' });
                if (r.ok) {
                  state.selectedLocGroup = 'all';
                  toast('Deleted folder "' + activeGroupObj.name + '"');
                  await refreshAll(false);
                } else toast((r.data && r.data.reason) || 'Delete failed', false);
              }
            });
          }
        });
      };
    }
    document.getElementById('rf-loc-search').oninput = function (e) {
      var pos = e.target.selectionStart;
      state.search = e.target.value;
      trackSearchDebounced('location', state.search);
      renderLocations(body);
      restoreFocus('rf-loc-search', pos);
    };
    body.querySelectorAll('[data-rf-rev-l]').forEach(function (b) {
      b.onclick = function () {
        var slug = b.getAttribute('data-rf-rev-l');
        var l = state.locations.find(function (x) { return x.slug === slug; });
        openRevisionsModal('location', slug, l ? l.name : slug);
      };
    });
    body.querySelectorAll('[data-rf-move-l]').forEach(function (sel) {
      sel.onchange = async function () {
        var slug = sel.getAttribute('data-rf-move-l');
        var nextGrp = sel.value;
        var r = await api('/admin/api/locations/' + encodeURIComponent(slug), {
          method: 'PATCH',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ group_slug: nextGrp })
        });
        if (r.ok) {
          toast(nextGrp ? 'Moved to folder' : 'Moved to Unassigned');
          await refreshAll(false);
        } else {
          toast((r.data && r.data.reason) || 'Move failed', false);
          renderLocations(body);
        }
      };
    });
    body.querySelectorAll('[data-rf-menu-l]').forEach(function (btn) {
      btn.onclick = function (ev) {
        ev.stopPropagation();
        var l = state.locations.find(function (x) { return x.slug === btn.getAttribute('data-rf-menu-l'); });
        if (!l) return;
        var revCnt = Number(l.revision_count || 0);
        var items = [
          { label: 'View Details', icon: EYE_SVG, onClick: function () { openGuestLocationModal(l); } },
          { label: 'Edit Location', icon: EDIT_SVG, onClick: function () { openLocationModal(l); } }
        ];
        if (revCnt > 0) {
          items.push({ label: 'View Changes (' + revCnt + ')', icon: RF_ICONS.clock, onClick: function () { openRevisionsModal('location', l.slug, l.name); } });
        }
        items.push({ divider: true });
        items.push({
          label: 'Delete Location',
          icon: TRASH_SVG,
          danger: true,
          onClick: function () {
            openConfirmModal({
              title: 'Delete Location "' + l.name + '"?',
              message: 'Delete location "' + l.name + '" and its ' + (l.image_count || 0) + ' reference photo(s)? This cannot be undone.',
              confirmLabel: 'Delete Location',
              onConfirm: async function () {
                var r = await api('/admin/api/locations/' + encodeURIComponent(l.slug), { method: 'DELETE' });
                if (r.ok) { toast('Deleted location'); await refreshAll(false); }
                else toast((r.data && r.data.reason) || 'Delete failed', false);
              }
            });
          }
        });
        openCardActionMenu(btn, items);
      };
    });
  }

  function openLocationModal(loc) {
    var wrap = document.createElement('div');
    wrap.className = 'rf-modal-backdrop';
    var defaultGrp = loc ? locGroupSlug(loc) : (state.selectedLocGroup !== 'all' && state.selectedLocGroup !== 'unassigned' ? state.selectedLocGroup : '');
    var grpSelectHtml =
      '<option value=""' + (!defaultGrp ? ' selected' : '') + '>Unassigned</option>' +
      state.locationGroups.map(function (g) {
        var gs = String(g.slug || '').toLowerCase();
        return '<option value="' + esc(gs) + '"' + (defaultGrp === gs ? ' selected' : '') + '>' + esc(g.name) + '</option>';
      }).join('');
    wrap.innerHTML =
      '<div class="rf-modal"><h2>' + (loc ? 'Edit Location' : 'Add Archival Location') + '</h2>' +
      '<form id="rf-l-form" novalidate><div class="rf-form-grid">' +
      '<div class="rf-field arkib-field"><label class="arkib-label" for="rf-l-name">Location Name</label><input class="rf-input arkib-input" id="rf-l-name" required value="' + esc(loc ? loc.name || '' : '') + '"/></div>' +
      '<div class="rf-field arkib-field"><label class="arkib-label" for="rf-l-group">Group Folder</label><select class="rf-select arkib-input" id="rf-l-group">' + grpSelectHtml + '</select></div>' +
      '<div class="rf-field arkib-field"><label class="arkib-label" for="rf-l-inst">Parent Institution</label><input class="rf-input arkib-input" id="rf-l-inst" value="' + esc(loc ? loc.parent_institution || '' : '') + '"/></div>' +
      '<div class="rf-field arkib-field"><label class="arkib-label" for="rf-l-cat">Category</label><input class="rf-input arkib-input" id="rf-l-cat" value="' + esc(loc ? loc.category || '' : '') + '"/></div>' +
      '<div class="rf-field arkib-field"><label class="arkib-label" for="rf-l-bld">Building / Wing</label><input class="rf-input arkib-input" id="rf-l-bld" value="' + esc(loc ? loc.building_or_wing || '' : '') + '"/></div>' +
      '<div class="rf-field arkib-field"><label class="arkib-label" for="rf-l-flr">Floor / Room</label><input class="rf-input arkib-input" id="rf-l-flr" value="' + esc(loc ? loc.floor_or_room || '' : '') + '"/></div>' +
      '<div class="rf-field arkib-field full"><label class="arkib-label" for="rf-l-addr">Address</label><input class="rf-input arkib-input" id="rf-l-addr" value="' + esc(loc ? loc.address || '' : '') + '"/></div>' +
      '<div class="rf-field arkib-field full"><label class="arkib-label" for="rf-l-gps">GPS Coordinates</label><input class="rf-input arkib-input" id="rf-l-gps" value="' + esc(loc ? loc.coordinates || '' : '') + '"/></div>' +
      '<div class="rf-field arkib-field full"><label class="arkib-label" for="rf-l-hist">Historical Significance</label><textarea class="rf-textarea arkib-input" id="rf-l-hist">' + esc(loc ? loc.historical_significance || '' : '') + '</textarea></div>' +
      '<div class="rf-field arkib-field full"><label class="arkib-label" for="rf-l-desc">Description</label><textarea class="rf-textarea arkib-input" id="rf-l-desc">' + esc(loc ? loc.description || '' : '') + '</textarea><div id="rf-l-desc-ai-slot"></div></div>' +
      '<div class="rf-field arkib-field full"><label class="arkib-label" for="rf-l-notes">Notes</label><textarea class="rf-textarea arkib-input" id="rf-l-notes">' + esc(loc ? loc.notes || '' : '') + '</textarea></div>' +
      (loc ? '<div class="rf-field arkib-field full"><label class="arkib-label">Reference Photos (click photo to view · auto-suggests description if empty)</label><div class="rf-gallery" id="rf-l-gal"></div><input class="rf-input arkib-input" id="rf-l-addimg" type="file" accept=".jpg,.jpeg,.png,.webp,.bmp" style="margin-top:8px"/></div>' : '') +
      '</div><div class="rf-actions" style="justify-content:flex-end;margin-top:16px">' +
      '<button type="button" class="rf-btn" id="rf-l-cancel">Cancel</button>' +
      '<button type="submit" class="rf-btn rf-btn-primary">Save Location</button></div></form></div>';

    document.body.appendChild(wrap);
    wrap.onclick = function (e) { if (e.target === wrap) wrap.remove(); };
    document.getElementById('rf-l-cancel').onclick = function () { wrap.remove(); };

    function renderLocGal(cur) {
      var gal = document.getElementById('rf-l-gal');
      if (!gal) return;
      var imgs = cur.images || [];
      gal.innerHTML = imgs.length ? imgs.map(function (im) {
        return '<div class="rf-tile"><img src="' + esc(apiUrl(im.admin_url)) + '" data-fn="' + esc(im.filename) + '" data-zoom="' + esc(apiUrl(im.admin_url)) + '"/><button type="button" class="rf-tile-del" data-del="' + esc(im.filename) + '" title="Delete photo">' + TRASH_SVG + '</button></div>';
      }).join('') : '<div style="font-size:.78rem;color:rgb(var(--text-secondary));padding:10px">No reference photos yet.</div>';
      gal.querySelectorAll('[data-zoom]').forEach(function (img, idx) {
        img.onclick = async function () {
          var items = locationViewerItems(cur);
          if (items.length) openViewer(items[idx] ? items[idx].src : img.getAttribute('data-zoom'), { gallery: items, index: Math.min(idx, items.length - 1) });
          else openViewer(img.getAttribute('data-zoom'), { title: cur.name || 'Location Photo', filename: img.getAttribute('data-fn') || '' });
          var descTa = document.getElementById('rf-l-desc');
          var slot = document.getElementById('rf-l-desc-ai-slot');
          var fn = img.getAttribute('data-fn');
          if (descTa && slot && fn && isMissingDescription(descTa.value)) {
            slot.innerHTML = '<div class="rf-ai-desc-box"><div class="rf-ai-desc-head"><span style="display:inline-flex;align-items:center;gap:6px">' + RF_ICONS.sparkles + '<span>AI Description Suggestion</span></span><span class="rf-badge rf-badge-info">Analyzing…</span></div><div class="rf-ai-desc-text" style="opacity:.8">Generating description from clicked photo…</div></div>';
            try {
              var res = await api('/admin/api/suggest-image-description', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ entity_type: 'location', slug: cur.slug, filename: fn, context_label: cur.name || cur.slug })
              });
              var sug = res.ok && res.data && res.data.suggested_description ? String(res.data.suggested_description).trim() : '';
              if (!sug) { slot.innerHTML = ''; return; }
              slot.innerHTML =
                '<div class="rf-ai-desc-box">' +
                '<div class="rf-ai-desc-head"><span style="display:inline-flex;align-items:center;gap:6px">' + RF_ICONS.sparkles + '<span>AI Suggested Location Description</span></span><span class="rf-badge rf-badge-ok">' + esc(res.data.source === 'ollama_vision' ? 'Local Vision AI' : 'Metadata Fallback') + '</span></div>' +
                '<div class="rf-ai-desc-text">' + esc(sug) + '</div>' +
                '<div class="rf-ai-desc-actions">' +
                '<button type="button" class="rf-btn rf-btn-primary rf-btn-sm" id="rf-l-ai-apply">' + RF_ICONS.check + '<span>Apply to Description</span></button>' +
                '<button type="button" class="rf-btn rf-btn-sm" id="rf-l-ai-dismiss">Dismiss</button>' +
                '</div></div>';
              document.getElementById('rf-l-ai-apply').onclick = function () { descTa.value = sug; slot.innerHTML = ''; descTa.focus(); toast('AI description applied'); };
              document.getElementById('rf-l-ai-dismiss').onclick = function () { slot.innerHTML = ''; };
            } catch (e) { slot.innerHTML = ''; }
          }
        };
      });
      gal.querySelectorAll('[data-del]').forEach(function (btn) {
        btn.onclick = function (e) {
          e.stopPropagation();
          var fn = btn.getAttribute('data-del');
          openConfirmModal({
            title: 'Delete Reference Photo?',
            message: 'Delete reference photo "' + fn + '" from ' + cur.name + '?',
            confirmLabel: 'Delete Photo',
            onConfirm: async function () {
              var r = await api('/admin/api/locations/' + encodeURIComponent(cur.slug) + '/images/' + encodeURIComponent(fn), { method: 'DELETE' });
              if (r.ok && r.data.location) { cur = r.data.location; renderLocGal(cur); toast('Photo deleted'); refreshAll(false); }
            }
          });
        };
      });
    }

    if (loc) {
      renderLocGal(loc);
      var upInput = document.getElementById('rf-l-addimg');
      async function doLocUpload(file, force) {
        var fd = new FormData();
        fd.append('image', file);
        var r = await api('/admin/api/locations/' + encodeURIComponent(loc.slug) + '/images' + (force ? '?force=1' : ''), { method: 'POST', body: fd });
        if (r.status === 409 && !force) {
          openConfirmModal({
            title: 'Duplicate Image Detected',
            message: (r.data.reason || 'This image already exists in the archive.') + ' Do you still want to upload a duplicate copy?',
            confirmLabel: 'Upload Anyway',
            primary: true,
            onConfirm: function () { return doLocUpload(file, true); },
            onCancel: function () { toast('Duplicate upload prevented', false); }
          });
          return;
        }
        if (r.ok && r.data.location) { loc = r.data.location; renderLocGal(loc); toast('Photo uploaded & indexed'); refreshAll(false); }
        else toast((r.data && r.data.reason) || 'Upload failed', false);
      }
      upInput.onchange = function () { if (upInput.files[0]) { doLocUpload(upInput.files[0], false); upInput.value = ''; } };
    }

    document.getElementById('rf-l-form').onsubmit = async function (ev) {
      ev.preventDefault();
      var lForm = ev.target;
      clearFormErrors(lForm);
      var lNameEl = document.getElementById('rf-l-name');
      if (!lNameEl.value.trim()) {
        setFieldError(lNameEl, 'Location name is required.');
        lNameEl.focus();
        return;
      }
      var payload = {
        name: document.getElementById('rf-l-name').value,
        group_slug: document.getElementById('rf-l-group').value,
        parent_institution: document.getElementById('rf-l-inst').value,
        category: document.getElementById('rf-l-cat').value,
        building_or_wing: document.getElementById('rf-l-bld').value,
        floor_or_room: document.getElementById('rf-l-flr').value,
        address: document.getElementById('rf-l-addr').value,
        coordinates: document.getElementById('rf-l-gps').value,
        historical_significance: document.getElementById('rf-l-hist').value,
        description: document.getElementById('rf-l-desc').value,
        notes: document.getElementById('rf-l-notes').value
      };
      var r = await api(loc ? '/admin/api/locations/' + encodeURIComponent(loc.slug) : '/admin/api/locations', {
        method: loc ? 'PATCH' : 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload)
      });
      if (r.ok) { wrap.remove(); toast(loc ? 'Location updated' : 'Location created'); await refreshAll(false); }
      else toast((r.data && r.data.reason) || 'Save failed', false);
    };
  }

  // ─── Tab 4: Archival Documents (with Maintainable Group Folders) ──────────
  function docGroupSlug(d) {
    return String(d.group_slug || '').trim().toLowerCase();
  }

  function docYearNum(d) {
    var raw = String((d && (d.year || d.gregorian_date_masihi || d.date_created)) || '');
    var m = raw.match(/\b(1\d{3}|20\d{2})\b/);
    return m ? parseInt(m[1], 10) : 0;
  }

  function openGuestDocumentModal(d) {
    if (!d) return;
    var guestMode = isGuest();
    if (guestMode) trackGuestView('document', d.slug, d.title, d.category || '');
    else {
      trackUserPref({
        event_type: 'click_document',
        category: d.category || '',
        source: d.author_or_source || '',
        group_folder: d.group || '',
        year: d.year || '',
        item_slug: d.slug,
        item_title: d.title || d.slug
      });
    }
    var files = Array.isArray(d.files) ? d.files : [];
    var yr = d.year || (docYearNum(d) ? String(docYearNum(d)) : '');
    var expBase = guestMode ? '/guest/api/documents/' : '/admin/api/documents/';
    var wrap = document.createElement('div');
    wrap.className = 'rf-modal-backdrop';
    wrap.innerHTML =
      '<div class="rf-modal" style="width:min(760px,100%)">' +
      '<div class="rf-modal-head"><div><span class="rf-pill ' + (guestMode ? 'rf-pill-guest' : '') + '" style="margin-bottom:6px;display:inline-flex">' + RF_ICONS.eye + '<span>' + (guestMode ? 'Read-Only Document' : 'Document Details') + '</span></span><h2>' + esc(d.title || d.slug) + '</h2></div>' +
      '<div style="display:flex;gap:8px">' +
      (guestMode ? '' : '<button type="button" class="rf-btn rf-btn-primary rf-btn-sm" id="rf-gd-edit">' + EDIT_SVG + '<span>Edit</span></button>') +
      '<button type="button" class="rf-btn rf-btn-sm" id="rf-gd-close">' + RF_ICONS.close + '<span>Close</span></button></div></div>' +
      '<div class="rf-guest-kv-grid">' +
      '<div class="rf-guest-kv"><span>Category</span><strong>' + esc(d.category || 'Uncategorized') + '</strong></div>' +
      '<div class="rf-guest-kv"><span>Group Folder</span><strong>' + esc(d.group || 'Unassigned') + '</strong></div>' +
      (yr ? '<div class="rf-guest-kv"><span>Year / Date</span><strong>' + esc(yr) + '</strong></div>' : '') +
      (d.author_or_source ? '<div class="rf-guest-kv"><span>Author / Source</span><strong>' + esc(d.author_or_source) + '</strong></div>' : '') +
      (d.subject ? '<div class="rf-guest-kv"><span>Subject</span><strong>' + esc(d.subject) + '</strong></div>' : '') +
      (d.script_type ? '<div class="rf-guest-kv"><span>Script / Language</span><strong>' + esc(d.script_type) + '</strong></div>' : '') +
      (d.summary ? '<div class="rf-guest-kv rf-guest-kv-full"><span>Summary</span><p style="margin:4px 0 0;white-space:pre-wrap;line-height:1.55">' + esc(d.summary) + '</p></div>' : '') +
      (d.jawi_text ? '<div class="rf-guest-kv rf-guest-kv-full"><span>Original Jawi Text (Teks Jawi Asal · RTL)</span><pre class="rf-guest-pre rf-jawi-preview" dir="rtl">' + esc(d.jawi_text) + '</pre></div>' : '') +
      (d.extracted_text ? '<div class="rf-guest-kv rf-guest-kv-full"><span>Transcribed / Extracted Text (Rumi)</span><pre class="rf-guest-pre">' + esc(d.extracted_text) + '</pre></div>' : '') +
      '</div>' +
      '<div class="rf-actions" style="margin:14px 0">' +
      '<a class="rf-btn rf-btn-sm" href="' + esc(apiUrl(expBase + encodeURIComponent(d.slug) + '/export/docx')) + '" download="' + esc(d.slug) + '.docx">' + RF_ICONS.download + '<span>Download DOCX</span></a>' +
      '<a class="rf-btn rf-btn-sm" href="' + esc(apiUrl(expBase + encodeURIComponent(d.slug) + '/export/pdf')) + '" download="' + esc(d.slug) + '.pdf">' + RF_ICONS.download + '<span>Download PDF</span></a>' +
      '</div>' +
      '<h3 class="rf-guest-sec-head">' + RF_ICONS.fileText + '<span>Attached Files (' + files.length + ')</span></h3>' +
      (files.length
        ? '<div class="rf-guest-gallery">' + (function () {
            var imgIdx = 0;
            return files.map(function (f) {
              if (f.is_image) {
                var curIdx = imgIdx++;
                return '<figure class="rf-guest-photo" data-rf-zoom-idx="' + curIdx + '" title="Click to inspect image and details">' +
                  '<img src="' + esc(apiUrl(f.admin_url)) + '" alt="' + esc(f.filename) + '"/>' +
                  '<figcaption>' + esc(f.filename) + '</figcaption>' +
                  '</figure>';
              }
              return '<div class="rf-guest-file-tile">' +
                '<div style="color:var(--ap-text-muted)">' + RF_ICONS.fileTextLg + '</div>' +
                '<div style="font-size:.82rem;font-weight:600;word-break:break-word">' + esc(f.filename) + '</div>' +
                '<a class="rf-btn rf-btn-sm" href="' + esc(apiUrl(f.admin_url)) + '" target="_blank" rel="noopener">' + RF_ICONS.externalLink + '<span>Open File</span></a>' +
                '</div>';
            }).join('');
          })() + '</div>'
        : '<div class="rf-empty">No files attached to this document.</div>') +
      '</div>';
    document.body.appendChild(wrap);
    wrap.onclick = function (e) { if (e.target === wrap) wrap.remove(); };
    wrap.querySelector('#rf-gd-close').onclick = function () { wrap.remove(); };
    var gdEdit = wrap.querySelector('#rf-gd-edit');
    if (gdEdit) gdEdit.onclick = function () { wrap.remove(); openDocumentModal(d); };
    var docViewerItems = documentViewerItems(d);
    wrap.querySelectorAll('[data-rf-zoom-idx]').forEach(function (el) {
      el.onclick = function () {
        var i = Number(el.getAttribute('data-rf-zoom-idx')) || 0;
        if (docViewerItems[i]) openViewer(docViewerItems[i].src, { gallery: docViewerItems, index: i });
      };
    });
  }

  function renderDocuments(body) {
    closeMenus();
    var guestMode = isGuest();
    var q = state.search.toLowerCase();
    var validSlugs = {};
    state.documentGroups.forEach(function (g) { validSlugs[String(g.slug || '').toLowerCase()] = true; });
    if (state.selectedDocGroup !== 'all' && state.selectedDocGroup !== 'unassigned' && !validSlugs[state.selectedDocGroup]) {
      state.selectedDocGroup = 'all';
    }

    var unassignedCnt = state.documents.filter(function (d) { return !docGroupSlug(d); }).length;
    var activeGroupObj = state.documentGroups.find(function (g) { return String(g.slug || '').toLowerCase() === state.selectedDocGroup; });

    // Collect distinct sources for source filter dropdown
    var sourceMap = {};
    state.documents.forEach(function (d) {
      var s = String(d.author_or_source || '').trim();
      if (s) sourceMap[s] = (sourceMap[s] || 0) + 1;
    });
    var allSources = Object.keys(sourceMap).sort(function (a, b) { return a.localeCompare(b); });

    var prefScores = (!guestMode && state.preferencesData && state.preferencesData.document_scores) || {};

    var list = state.documents.filter(function (d) {
      var gs = docGroupSlug(d);
      if (state.selectedDocGroup === 'unassigned' && gs) return false;
      if (state.selectedDocGroup !== 'all' && state.selectedDocGroup !== 'unassigned' && gs !== state.selectedDocGroup) return false;
      if (state.docCategoryFilter !== 'all') {
        var catLc = String(d.category || '').trim().toLowerCase();
        if (state.docCategoryFilter === 'uncategorized') {
          if (catLc) return false;
        } else if (catLc !== state.docCategoryFilter.toLowerCase()) {
          return false;
        }
      }
      if (state.docSourceFilter !== 'all') {
        var srcVal = String(d.author_or_source || '').trim();
        if (srcVal !== state.docSourceFilter) return false;
      }
      if (!q) return true;
      var hay = [d.title, d.subject, d.category, d.year, d.author_or_source, d.group, d.script_type, d.reference_code, d.origin_location, d.summary, d.jawi_text, String(d.extracted_text || '').slice(0, 600), d.notes].join(' ').toLowerCase();
      return hay.indexOf(q) !== -1;
    });

    list.sort(function (a, b) {
      if (state.docSort === 'category') {
        return String(a.category || 'zzz').localeCompare(String(b.category || 'zzz')) || String(a.title || '').localeCompare(String(b.title || ''));
      }
      if (state.docSort === 'year_desc') {
        return (docYearNum(b) - docYearNum(a)) || String(a.title || '').localeCompare(String(b.title || ''));
      }
      if (state.docSort === 'year_asc') {
        var ya = docYearNum(a) || 99999;
        var yb = docYearNum(b) || 99999;
        return (ya - yb) || String(a.title || '').localeCompare(String(b.title || ''));
      }
      if (state.docSort === 'source') {
        return String(a.author_or_source || 'zzz').localeCompare(String(b.author_or_source || 'zzz')) || String(a.title || '').localeCompare(String(b.title || ''));
      }
      if (state.docSort === 'title') {
        return String(a.title || '').localeCompare(String(b.title || ''));
      }
      if (!guestMode && state.docSort === 'for_you') {
        var sa = Number(prefScores[a.slug] || 0);
        var sb = Number(prefScores[b.slug] || 0);
        return (sb - sa) || String(b.updated_at || '').localeCompare(String(a.updated_at || ''));
      }
      return String(b.updated_at || b.created_at || '').localeCompare(String(a.updated_at || a.created_at || ''));
    });

    var folderDropdownHtml =
      '<select class="rf-filter-select" id="rf-doc-grp-sel" aria-label="Filter by folder">' +
      '<option value="all"' + (state.selectedDocGroup === 'all' ? ' selected' : '') + '>Folder: All (' + state.documents.length + ')</option>' +
      state.documentGroups.map(function (g) {
        var gs = String(g.slug || '').toLowerCase();
        var cnt = state.documents.filter(function (d) { return docGroupSlug(d) === gs; }).length;
        return '<option value="' + esc(gs) + '"' + (state.selectedDocGroup === gs ? ' selected' : '') + '>Folder: ' + esc(g.name) + ' (' + cnt + ')</option>';
      }).join('') +
      '<option value="unassigned"' + (state.selectedDocGroup === 'unassigned' ? ' selected' : '') + '>Folder: Unassigned (' + unassignedCnt + ')</option>' +
      '</select>' +
      (!guestMode && activeGroupObj ? '<button type="button" class="rf-btn" id="rf-doc-grp-manage" style="height:40px" title="Rename or delete selected folder">' + DOTS_SVG + '</button>' : '');

    var catFilterHtml =
      '<select class="rf-filter-select" id="rf-doc-cat-filter" aria-label="Filter by category">' +
      '<option value="all"' + (state.docCategoryFilter === 'all' ? ' selected' : '') + '>Category: All</option>' +
      state.categories.map(function (c) {
        return '<option value="' + esc(c.name) + '"' + (state.docCategoryFilter === c.name ? ' selected' : '') + '>Category: ' + esc(c.name) + ' (' + Number(c.document_count || 0) + ')</option>';
      }).join('') +
      '<option value="uncategorized"' + (state.docCategoryFilter === 'uncategorized' ? ' selected' : '') + '>Category: Uncategorized</option>' +
      '</select>';

    var srcFilterHtml =
      '<select class="rf-filter-select" id="rf-doc-src-filter" aria-label="Filter by source">' +
      '<option value="all"' + (state.docSourceFilter === 'all' ? ' selected' : '') + '>Source: All</option>' +
      allSources.map(function (s) {
        return '<option value="' + esc(s) + '"' + (state.docSourceFilter === s ? ' selected' : '') + '>Source: ' + esc(s) + ' (' + sourceMap[s] + ')</option>';
      }).join('') +
      '</select>';

    var sortHtml =
      '<select class="rf-filter-select" id="rf-doc-sort-sel" aria-label="Sort documents">' +
      '<option value="newest"' + (state.docSort === 'newest' ? ' selected' : '') + '>Sort: Newest Updated</option>' +
      (guestMode ? '' : '<option value="for_you"' + (state.docSort === 'for_you' ? ' selected' : '') + '>Sort: For You (Preferences)</option>') +
      '<option value="category"' + (state.docSort === 'category' ? ' selected' : '') + '>Sort: Category (A–Z)</option>' +
      '<option value="year_desc"' + (state.docSort === 'year_desc' ? ' selected' : '') + '>Sort: Year (Newest)</option>' +
      '<option value="year_asc"' + (state.docSort === 'year_asc' ? ' selected' : '') + '>Sort: Year (Oldest)</option>' +
      '<option value="source"' + (state.docSort === 'source' ? ' selected' : '') + '>Sort: Source (A–Z)</option>' +
      '<option value="title"' + (state.docSort === 'title' ? ' selected' : '') + '>Sort: Title (A–Z)</option>' +
      '</select>';

    var groupOpts = function (curSlug) {
      return '<option value=""' + (!curSlug ? ' selected' : '') + '>Unassigned</option>' +
        state.documentGroups.map(function (g) {
          var gs = String(g.slug || '').toLowerCase();
          return '<option value="' + esc(gs) + '"' + (curSlug === gs ? ' selected' : '') + '>' + esc(g.name) + '</option>';
        }).join('');
    };

    // Personalized recommendation bar based on click preferences (Admin only)
    var recs = (!guestMode && state.preferencesData && state.preferencesData.recommended_documents) || [];
    var prefRecHtml = recs.length ? (
      '<div class="rf-pref-strip">' +
      '<div class="rf-pref-strip-head"><span>Recommended Based on Your Activity</span>' +
      '<button type="button" class="rf-btn rf-btn-sm" id="rf-open-prefs-inline">' + RF_ICONS.sliders + '<span>Customize Preferences</span></button></div>' +
      '<div class="rf-pref-cards">' +
      recs.slice(0, 4).map(function (r) {
        return '<button type="button" class="rf-pref-chip" data-rf-pref-open="' + esc(r.slug) + '">' +
          '<div class="rf-pref-chip-title">' + esc(r.title || r.slug) + '</div>' +
          '<div class="rf-pref-chip-meta">' + esc((r.match_reasons || []).slice(0, 2).join(' · ') || 'Related item') + '</div>' +
          '</button>';
      }).join('') +
      '</div></div>'
    ) : '';

    var exportBase = guestMode ? '/guest/api/documents/' : '/admin/api/documents/';

    body.innerHTML =
      '<div class="rf-section-head"><div><h2>Archival Documents &amp; Manuscripts' + (activeGroupObj ? ' — ' + esc(activeGroupObj.name) : state.selectedDocGroup === 'unassigned' ? ' — Unassigned' : '') + '</h2>' +
      '<p>' + esc(activeGroupObj && activeGroupObj.description ? activeGroupObj.description : (guestMode ? 'Browse, filter, and download digitized archival records by category, year, or source (read-only).' : 'Organize, filter, and sort digitized records by category, year, source, or your learned preferences.')) + '</p></div>' +
      (guestMode ? '' : '<div class="rf-head-actions">' +
      '<button type="button" class="rf-btn" id="rf-manage-cats-btn">' + RF_ICONS.tag + '<span>Categories</span></button>' +
      '<button type="button" class="rf-btn" id="rf-my-prefs-btn">' + RF_ICONS.sliders + '<span>My Preferences</span></button>' +
      '<button type="button" class="rf-btn" id="rf-add-dgrp-btn">' + RF_ICONS.folderPlus + '<span>New Folder</span></button>' +
      '<button type="button" class="rf-btn rf-btn-primary" id="rf-add-doc-btn">' + RF_ICONS.plus + '<span>Add Document</span></button>' +
      '</div>') + '</div>' +
      prefRecHtml +
      '<div class="rf-toolbar rf-toolbar-wrap">' +
      folderDropdownHtml + catFilterHtml + srcFilterHtml + sortHtml +
      '<div class="rf-search-wrap">' +
      '<span class="rf-search-ico">' + RF_ICONS.search + '</span>' +
      '<input class="rf-search-input" id="rf-doc-search" type="search" placeholder="Search title, category, year, source, or text…" value="' + esc(state.search) + '"/>' +
      '</div>' +
      '</div>' +
      '<div class="rf-grid">' +
      (list.length ? list.map(function (d) {
        var yr = d.year || (docYearNum(d) ? String(docYearNum(d)) : '');
        var sub = [d.category, yr, d.author_or_source, d.script_type].filter(Boolean).join(' · ') || 'Archival Document';
        var verdict = d.authenticity_report && d.authenticity_report.verdict ? '<span class="rf-badge rf-badge-warn">' + esc(d.authenticity_report.verdict) + '</span>' : '';
        var revCnt = Number(d.revision_count || 0);
        var revBadge = (!guestMode && revCnt > 0) ? '<span class="rf-badge">' + revCnt + ' revision' + (revCnt === 1 ? '' : 's') + '</span>' : '';
        var curGs = docGroupSlug(d);
        var firstImg = (d.files || []).find(function (f) { return f.is_image; });
        var thumbHtml = firstImg
          ? '<img class="rf-thumb" data-rf-zoom-d="' + esc(d.slug) + '" style="cursor:pointer" title="Click to inspect image and details" src="' + esc(apiUrl(firstImg.admin_url)) + '" alt="' + esc(d.title) + '"/>'
          : '<div class="rf-thumb">' + RF_ICONS.fileTextLg + '</div>';
        var footerHtml = guestMode
          ? '<div class="rf-card-footer">' +
            '<span class="rf-card-folder-pill" title="Group folder">' + esc(d.group || 'Unassigned') + '</span>' +
            '<div class="rf-card-footer-right">' +
            '<button type="button" class="rf-view-link" data-rf-view-d="' + esc(d.slug) + '">' + EYE_SVG + '<span>View Details</span></button>' +
            '<button type="button" class="rf-btn rf-card-menu-btn" data-rf-menu-dg="' + esc(d.slug) + '" title="Download options (DOCX, PDF)" aria-label="Download options">' + DOTS_SVG + '</button>' +
            '</div></div>'
          : '<div class="rf-card-footer">' +
            '<select class="rf-move-sel" data-rf-move-d="' + esc(d.slug) + '" title="Change group folder">' + groupOpts(curGs) + '</select>' +
            '<div class="rf-card-footer-right"><button type="button" class="rf-btn rf-card-menu-btn" data-rf-menu-d="' + esc(d.slug) + '" title="Actions (View, Edit, Export, Delete)" aria-label="Document actions">' + DOTS_SVG + '</button></div>' +
            '</div>';
        return '<article class="rf-card">' + thumbHtml + '<div class="rf-card-body">' +
          '<h3 class="rf-card-title-link" data-rf-view-d="' + esc(d.slug) + '" role="button" tabindex="0" title="View details: ' + esc(d.title) + '">' + esc(d.title) + '</h3>' +
          '<div class="rf-sub" title="' + esc(sub) + '">' + esc(sub) + '</div>' +
          (d.jawi_text ? '<p class="rf-desc rf-jawi-card-snippet" dir="rtl" title="Preserved Original Jawi Text">' + esc(d.jawi_text) + '</p>' : '') +
          '<p class="rf-desc">' + esc(d.summary || d.extracted_text || 'No summary yet.') + '</p>' +
          '<div class="rf-meta"><span>' + (d.file_count || 0) + ' file(s)</span>' + verdict + revBadge + '</div>' +
          footerHtml + '</div></article>';
      }).join('') : '<div class="rf-empty"><strong>No matching documents</strong><span>' + (guestMode ? 'No archival documents match your filters.' : 'Click Add Document to archive a new record.') + '</span></div>') +
      '</div>';

    var manageCatsBtn = document.getElementById('rf-manage-cats-btn');
    if (manageCatsBtn) manageCatsBtn.onclick = function () { openCategoriesModal(); };
    var myPrefsBtn = document.getElementById('rf-my-prefs-btn');
    if (myPrefsBtn) myPrefsBtn.onclick = function () { openPreferencesModal(); };
    var inlinePrefs = document.getElementById('rf-open-prefs-inline');
    if (inlinePrefs) inlinePrefs.onclick = function () { openPreferencesModal(); };
    var addDgrpBtn = document.getElementById('rf-add-dgrp-btn');
    if (addDgrpBtn) addDgrpBtn.onclick = function () { openGroupModal('document', null); };
    var addDocBtn = document.getElementById('rf-add-doc-btn');
    if (addDocBtn) addDocBtn.onclick = function () { openDocumentModal(null); };
    body.querySelectorAll('[data-rf-zoom-d]').forEach(function (imgEl) {
      imgEl.onclick = function () {
        var d = state.documents.find(function (x) { return x.slug === imgEl.getAttribute('data-rf-zoom-d'); });
        var items = documentViewerItems(d);
        if (items.length) openViewer(items[0].src, { gallery: items, index: 0 });
      };
    });
    bindViewTriggers(body, 'data-rf-view-d', function (slug) {
      var d = state.documents.find(function (x) { return x.slug === slug; });
      if (d) openGuestDocumentModal(d);
    });

    document.getElementById('rf-doc-grp-sel').onchange = function (e) {
      state.selectedDocGroup = e.target.value;
      if (state.selectedDocGroup !== 'all' && state.selectedDocGroup !== 'unassigned') {
        var grpObj = state.documentGroups.find(function (x) { return String(x.slug || '').toLowerCase() === state.selectedDocGroup; });
        trackUserPref({ event_type: 'filter_folder', group_folder: grpObj ? grpObj.name : state.selectedDocGroup });
      }
      renderDocuments(body);
    };
    var manageDocGrp = document.getElementById('rf-doc-grp-manage');
    if (manageDocGrp && activeGroupObj) {
      manageDocGrp.onclick = function (ev) {
        ev.stopPropagation();
        var gs = String(activeGroupObj.slug || '').toLowerCase();
        var memberCnt = state.documents.filter(function (d) { return docGroupSlug(d) === gs; }).length;
        openFolderMenu(manageDocGrp, {
          onRename: function () { openGroupModal('document', activeGroupObj); },
          onDelete: function () {
            openConfirmModal({
              title: 'Delete Group Folder "' + activeGroupObj.name + '"?',
              message: 'This removes the "' + activeGroupObj.name + '" folder. The ' + memberCnt + ' document' + (memberCnt === 1 ? '' : 's') + ' inside will NOT be deleted — they will move safely to Unassigned.',
              confirmLabel: 'Delete Folder',
              onConfirm: async function () {
                var r = await api('/admin/api/document-groups/' + encodeURIComponent(activeGroupObj.slug), { method: 'DELETE' });
                if (r.ok) {
                  state.selectedDocGroup = 'all';
                  toast('Deleted folder "' + activeGroupObj.name + '"');
                  await refreshAll(false);
                } else toast((r.data && r.data.reason) || 'Delete failed', false);
              }
            });
          }
        });
      };
    }

    document.getElementById('rf-doc-cat-filter').onchange = function (e) {
      state.docCategoryFilter = e.target.value;
      if (state.docCategoryFilter !== 'all' && state.docCategoryFilter !== 'uncategorized') {
        trackUserPref({ event_type: 'filter_category', category: state.docCategoryFilter });
      }
      renderDocuments(body);
    };
    document.getElementById('rf-doc-src-filter').onchange = function (e) {
      state.docSourceFilter = e.target.value;
      if (state.docSourceFilter !== 'all') {
        trackUserPref({ event_type: 'filter_source', source: state.docSourceFilter });
      }
      renderDocuments(body);
    };
    document.getElementById('rf-doc-sort-sel').onchange = function (e) {
      state.docSort = e.target.value;
      renderDocuments(body);
    };
    document.getElementById('rf-doc-search').oninput = function (e) {
      var pos = e.target.selectionStart;
      state.search = e.target.value;
      trackSearchDebounced('document', state.search);
      renderDocuments(body);
      restoreFocus('rf-doc-search', pos);
    };

    body.querySelectorAll('[data-rf-pref-open]').forEach(function (b) {
      b.onclick = function () {
        var slug = b.getAttribute('data-rf-pref-open');
        var d = state.documents.find(function (x) { return x.slug === slug; });
        if (d) {
          trackUserPref({
            event_type: 'click_document',
            category: d.category || '',
            source: d.author_or_source || '',
            group_folder: d.group || '',
            year: d.year || '',
            tags: Array.isArray(d.key_topics) ? d.key_topics : [],
            item_slug: d.slug,
            item_title: d.title || ''
          });
          openDocumentModal(d);
        }
      };
    });
    body.querySelectorAll('[data-rf-rev-d]').forEach(function (b) {
      b.onclick = function () {
        var slug = b.getAttribute('data-rf-rev-d');
        var d = state.documents.find(function (x) { return x.slug === slug; });
        openRevisionsModal('document', slug, d ? d.title : slug);
      };
    });
    body.querySelectorAll('[data-rf-exp-d]').forEach(function (a) {
      a.addEventListener('click', function () {
        var slug = a.getAttribute('data-rf-exp-d');
        var d = state.documents.find(function (x) { return x.slug === slug; });
        if (d) {
          trackUserPref({
            event_type: 'export',
            category: d.category || '',
            source: d.author_or_source || '',
            group_folder: d.group || '',
            year: d.year || '',
            item_slug: d.slug,
            item_title: d.title || ''
          });
        }
      });
    });
    body.querySelectorAll('[data-rf-move-d]').forEach(function (sel) {
      sel.onchange = async function () {
        var slug = sel.getAttribute('data-rf-move-d');
        var nextGrp = sel.value;
        var r = await api('/admin/api/documents/' + encodeURIComponent(slug), {
          method: 'PATCH',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ group_slug: nextGrp })
        });
        if (r.ok) {
          toast(nextGrp ? 'Moved to folder' : 'Moved to Unassigned');
          await refreshAll(false);
        } else {
          toast((r.data && r.data.reason) || 'Move failed', false);
          renderDocuments(body);
        }
      };
    });
    body.querySelectorAll('[data-rf-menu-dg]').forEach(function (btn) {
      btn.onclick = function (ev) {
        ev.stopPropagation();
        var d = state.documents.find(function (x) { return x.slug === btn.getAttribute('data-rf-menu-dg'); });
        if (!d) return;
        openCardActionMenu(btn, [
          { label: 'View Details', icon: EYE_SVG, onClick: function () { openGuestDocumentModal(d); } },
          { label: 'Download DOCX', icon: RF_ICONS.download, href: apiUrl(exportBase + encodeURIComponent(d.slug) + '/export/docx'), download: d.slug + '.docx' },
          { label: 'Download PDF', icon: RF_ICONS.download, href: apiUrl(exportBase + encodeURIComponent(d.slug) + '/export/pdf'), download: d.slug + '.pdf' }
        ]);
      };
    });
    body.querySelectorAll('[data-rf-menu-d]').forEach(function (btn) {
      btn.onclick = function (ev) {
        ev.stopPropagation();
        var d = state.documents.find(function (x) { return x.slug === btn.getAttribute('data-rf-menu-d'); });
        if (!d) return;
        var revCnt = Number(d.revision_count || 0);
        var trackExp = function () {
          trackUserPref({
            event_type: 'export',
            category: d.category || '',
            source: d.author_or_source || '',
            group_folder: d.group || '',
            year: d.year || '',
            item_slug: d.slug,
            item_title: d.title || ''
          });
        };
        var items = [
          { label: 'View Details', icon: EYE_SVG, onClick: function () { openGuestDocumentModal(d); } },
          {
            label: 'Edit Document',
            icon: EDIT_SVG,
            onClick: function () {
              trackUserPref({
                event_type: 'click_document',
                category: d.category || '',
                source: d.author_or_source || '',
                group_folder: d.group || '',
                year: d.year || '',
                tags: Array.isArray(d.key_topics) ? d.key_topics : [],
                item_slug: d.slug,
                item_title: d.title || ''
              });
              openDocumentModal(d);
            }
          },
          { label: 'Download DOCX', icon: RF_ICONS.download, href: apiUrl(exportBase + encodeURIComponent(d.slug) + '/export/docx'), download: d.slug + '.docx', onClick: trackExp },
          { label: 'Download PDF', icon: RF_ICONS.download, href: apiUrl(exportBase + encodeURIComponent(d.slug) + '/export/pdf'), download: d.slug + '.pdf', onClick: trackExp }
        ];
        if (revCnt > 0) {
          items.push({ label: 'View Changes (' + revCnt + ')', icon: RF_ICONS.clock, onClick: function () { openRevisionsModal('document', d.slug, d.title || d.slug); } });
        }
        items.push({ divider: true });
        items.push({
          label: 'Delete Document',
          icon: TRASH_SVG,
          danger: true,
          onClick: function () {
            openConfirmModal({
              title: 'Delete Document "' + d.title + '"?',
              message: 'Delete document "' + d.title + '" and its ' + (d.file_count || 0) + ' uploaded file(s)? This cannot be undone.',
              confirmLabel: 'Delete Document',
              onConfirm: async function () {
                var r = await api('/admin/api/documents/' + encodeURIComponent(d.slug), { method: 'DELETE' });
                if (r.ok) { toast('Deleted document'); await refreshAll(false); }
                else toast((r.data && r.data.reason) || 'Delete failed', false);
              }
            });
          }
        });
        openCardActionMenu(btn, items);
      };
    });
  }

  function openDocumentModal(doc) {
    var wrap = document.createElement('div');
    wrap.className = 'rf-modal-backdrop';
    var scripts = ['Jawi', 'Rumi / Bahasa Melayu', 'English', 'Multilingual (BM / Jawi / EN)'];
    var pendingInitialFile = null;
    var lastSuggestions = null;

    var prefSummary = (state.preferencesData && state.preferencesData.preferences) || {};
    var topCat = (prefSummary.top_categories && prefSummary.top_categories[0] && prefSummary.top_categories[0].value) || '';
    var topSrc = (prefSummary.top_sources && prefSummary.top_sources[0] && prefSummary.top_sources[0].value) || '';
    var topFld = (prefSummary.top_folders && prefSummary.top_folders[0] && prefSummary.top_folders[0].value) || '';

    var defaultGrp = doc
      ? docGroupSlug(doc)
      : (state.selectedDocGroup !== 'all' && state.selectedDocGroup !== 'unassigned'
        ? state.selectedDocGroup
        : (topFld ? (state.documentGroups.find(function (g) { return g.name === topFld; }) || {}).slug || '' : ''));
    var grpSelectHtml =
      '<option value=""' + (!defaultGrp ? ' selected' : '') + '>Unassigned</option>' +
      state.documentGroups.map(function (g) {
        var gs = String(g.slug || '').toLowerCase();
        return '<option value="' + esc(gs) + '"' + (defaultGrp === gs ? ' selected' : '') + '>' + esc(g.name) + '</option>';
      }).join('');

    var curCat = doc ? (doc.category || '') : topCat;
    var catOptionsHtml = '<option value="">— Select Category —</option>' +
      state.categories.map(function (c) {
        var sel = curCat && c.name.toLowerCase() === curCat.toLowerCase();
        return '<option value="' + esc(c.name) + '"' + (sel ? ' selected' : '') + '>' + esc(c.name) + '</option>';
      }).join('');
    if (curCat && !state.categories.some(function (c) { return c.name.toLowerCase() === curCat.toLowerCase(); })) {
      catOptionsHtml += '<option value="' + esc(curCat) + '" selected>' + esc(curCat) + '</option>';
    }

    var knownSources = {};
    if (topSrc) knownSources[topSrc] = true;
    (prefSummary.top_sources || []).forEach(function (x) { if (x.value) knownSources[x.value] = true; });
    state.documents.forEach(function (d) { if (d.author_or_source) knownSources[d.author_or_source] = true; });
    var sourceDatalistHtml = Object.keys(knownSources).map(function (s) {
      return '<option value="' + esc(s) + '"></option>';
    }).join('');

    wrap.innerHTML =
      '<div class="rf-modal"><h2>' + (doc ? 'Edit Document' : 'Add Archival Document') + '</h2>' +
      '<div class="rf-ai-suggest-box">' +
      '<div class="rf-ai-suggest-head"><strong style="display:inline-flex;align-items:center;gap:6px">' + RF_ICONS.sparkles + '<span>AI Content Auto-Fill</span></strong><span>Upload an image, PDF, DOCX, or text file — AI will read it and suggest Category, Subject, Year, and Source.</span></div>' +
      '<div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap">' +
      '<input class="rf-input" id="rf-d-aifile" type="file" style="flex:1;min-width:200px" accept=".txt,.md,.csv,.json,.html,.htm,.xml,.pdf,.docx,.jpg,.jpeg,.png,.webp,.bmp"/>' +
      '<button type="button" class="rf-btn rf-btn-primary rf-btn-sm" id="rf-d-analyze-btn">' + RF_ICONS.sparkles + '<span>Analyze &amp; Suggest Fields</span></button>' +
      '</div>' +
      '<div id="rf-d-ai-results" style="margin-top:8px"></div>' +
      '</div>' +
      '<form id="rf-d-form" novalidate><div class="rf-form-grid">' +
      '<div class="rf-field arkib-field"><label class="arkib-label" for="rf-d-title">Subject / Title</label><input class="rf-input arkib-input" id="rf-d-title" required value="' + esc(doc ? doc.title || '' : '') + '"/></div>' +
      '<div class="rf-field"><label>Group Folder</label><select class="rf-select" id="rf-d-group">' + grpSelectHtml + '</select></div>' +
      '<div class="rf-field"><label>Category</label><select class="rf-select" id="rf-d-cat">' + catOptionsHtml + '</select></div>' +
      '<div class="rf-field"><label>Year (Masihi)</label><input class="rf-input" id="rf-d-year" placeholder="e.g. 1957" value="' + esc(doc ? (doc.year || (docYearNum(doc) ? String(docYearNum(doc)) : '')) : '') + '"/></div>' +
      '<div class="rf-field"><label>Source / Agency / Donor</label><input class="rf-input" id="rf-d-auth" list="rf-d-src-list" placeholder="e.g. Arkib Negara Malaysia" value="' + esc(doc ? doc.author_or_source || '' : topSrc) + '"/><datalist id="rf-d-src-list">' + sourceDatalistHtml + '</datalist></div>' +
      '<div class="rf-field"><label>Reference Code</label><input class="rf-input" id="rf-d-ref" value="' + esc(doc ? doc.reference_code || '' : '') + '"/></div>' +
      '<div class="rf-field"><label>Script / Writing System</label><select class="rf-select" id="rf-d-script">' +
      scripts.map(function (s) { return '<option value="' + esc(s) + '"' + (doc && doc.script_type && doc.script_type.toLowerCase() === s.toLowerCase() ? ' selected' : '') + '>' + esc(s) + '</option>'; }).join('') +
      '</select></div>' +
      '<div class="rf-field"><label>Full Date / Era</label><input class="rf-input" id="rf-d-date" placeholder="e.g. 31 Aug 1957 or 13 Muharam 1324H" value="' + esc(doc ? (doc.date_created || [doc.hijri_date, doc.gregorian_date_masihi].filter(Boolean).join(' · ')) : '') + '"/></div>' +
      '<div class="rf-field full"><label>Origin / Location</label><input class="rf-input" id="rf-d-orig" value="' + esc(doc ? doc.origin_location || '' : '') + '"/></div>' +
      (doc ? '<div class="rf-field full"><label>Uploaded Files (duplicate &amp; change-tracked)</label><div id="rf-d-files" style="display:flex;flex-wrap:wrap;gap:8px;margin-bottom:6px"></div><input class="rf-input" id="rf-d-addfile" type="file" accept=".txt,.md,.csv,.json,.html,.htm,.xml,.pdf,.docx,.jpg,.jpeg,.png,.webp,.bmp"/><div id="rf-d-authinfo" style="font-size:.8rem;margin-top:6px"></div></div>' : '') +
      '<div class="rf-field full"><div style="display:flex;justify-content:space-between;align-items:center"><label>Summary</label>' + (doc ? '<button type="button" class="rf-btn rf-btn-ok rf-btn-sm" id="rf-d-sum-btn">' + RF_ICONS.sparkles + '<span>Auto-Summarize</span></button>' : '') + '</div><textarea class="rf-textarea" id="rf-d-sum">' + esc(doc ? doc.summary || '' : '') + '</textarea></div>' +
      '<div class="rf-field arkib-field full"><div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:6px"><label class="arkib-label" for="rf-d-jawi" style="margin-bottom:0">Original Jawi / Script Text (Teks Jawi Asal · RTL — Preserved)</label><button type="button" class="rf-btn rf-btn-sm" id="rf-d-decode-jawi-btn" title="Transliterate Jawi into Rumi below">' + RF_ICONS.refresh + '<span>Decode Jawi &rarr; Rumi</span></button></div><textarea class="rf-textarea arkib-input rf-jawi-doc-ta" id="rf-d-jawi" dir="rtl" placeholder="توليس اتاو سيمڤن تيکس جاوي اصل دسيني...">' + esc(doc ? doc.jawi_text || '' : '') + '</textarea></div>' +
      '<div class="rf-field arkib-field full"><label class="arkib-label" for="rf-d-text">Digitized / Transcribed Text (Rumi)</label><textarea class="rf-textarea arkib-input" id="rf-d-text" style="min-height:110px">' + esc(doc ? doc.extracted_text || '' : '') + '</textarea></div>' +
      '<div class="rf-field"><label>Key Topics (comma-separated)</label><input class="rf-input" id="rf-d-topics" value="' + esc(doc && Array.isArray(doc.key_topics) ? doc.key_topics.join(', ') : '') + '"/></div>' +
      '<div class="rf-field"><label>Key Names (comma-separated)</label><input class="rf-input" id="rf-d-names" value="' + esc(doc && Array.isArray(doc.key_names) ? doc.key_names.join(', ') : '') + '"/></div>' +
      '<div class="rf-field full"><label>Key Dates (comma-separated)</label><input class="rf-input" id="rf-d-dates" value="' + esc(doc && Array.isArray(doc.key_dates) ? doc.key_dates.join(', ') : '') + '"/></div>' +
      '<div class="rf-field full"><label>Notes</label><textarea class="rf-textarea" id="rf-d-notes">' + esc(doc ? doc.notes || '' : '') + '</textarea></div>' +
      '</div><div class="rf-actions" style="justify-content:space-between;margin-top:16px">' +
      (doc && Number(doc.revision_count || 0) > 0 ? '<button type="button" class="rf-btn" id="rf-d-compare-btn">' + RF_ICONS.clock + '<span>Compare Changes (' + doc.revision_count + ')</span></button>' : '<span></span>') +
      '<div style="display:flex;gap:8px"><button type="button" class="rf-btn" id="rf-d-cancel">Cancel</button>' +
      '<button type="submit" class="rf-btn rf-btn-primary">Save Document</button></div></div></form></div>';

    document.body.appendChild(wrap);
    wrap.onclick = function (e) { if (e.target === wrap) wrap.remove(); };
    document.getElementById('rf-d-cancel').onclick = function () { wrap.remove(); };
    var cmpBtn = document.getElementById('rf-d-compare-btn');
    if (cmpBtn && doc) {
      cmpBtn.onclick = function () { openRevisionsModal('document', doc.slug, doc.title || doc.slug); };
    }

    function applySuggestedField(field, val) {
      if (!val) return;
      if (field === 'category') {
        var sel = document.getElementById('rf-d-cat');
        var found = false;
        for (var i = 0; i < sel.options.length; i++) {
          if (sel.options[i].value.toLowerCase() === String(val).toLowerCase()) {
            sel.selectedIndex = i;
            found = true;
            break;
          }
        }
        if (!found) {
          var opt = document.createElement('option');
          opt.value = val;
          opt.textContent = val;
          opt.selected = true;
          sel.appendChild(opt);
        }
      } else if (field === 'title' || field === 'subject') {
        document.getElementById('rf-d-title').value = val;
      } else if (field === 'year') {
        document.getElementById('rf-d-year').value = val;
        if (!document.getElementById('rf-d-date').value.trim()) {
          document.getElementById('rf-d-date').value = val;
        }
      } else if (field === 'author_or_source' || field === 'source') {
        document.getElementById('rf-d-auth').value = val;
      } else if (field === 'summary') {
        document.getElementById('rf-d-sum').value = val;
      } else if (field === 'script_type') {
        var scSel = document.getElementById('rf-d-script');
        for (var j = 0; j < scSel.options.length; j++) {
          if (scSel.options[j].value.toLowerCase().indexOf(String(val).toLowerCase()) !== -1) {
            scSel.selectedIndex = j;
            break;
          }
        }
      }
    }

    var aiFileInput = document.getElementById('rf-d-aifile');
    var aiBtn = document.getElementById('rf-d-analyze-btn');
    var aiOut = document.getElementById('rf-d-ai-results');
    async function runAiUploadAnalysis() {
      var f = aiFileInput.files && aiFileInput.files[0];
      if (!f) { toast('Choose an image or document file first', false); return; }
      pendingInitialFile = f;
      aiBtn.disabled = true;
      aiBtn.textContent = 'Analyzing…';
      aiOut.innerHTML = '<div style="font-size:.82rem;color:rgb(var(--text-secondary))">Reading file content and generating field suggestions…</div>';
      try {
        var fd = new FormData();
        fd.append('file', f);
        var r = await api('/admin/api/analyze-upload', { method: 'POST', body: fd });
        if (!r.ok) {
          aiOut.innerHTML = '<div class="rf-err-banner">' + esc((r.data && r.data.reason) || 'Analysis failed') + '</div>';
          return;
        }
        lastSuggestions = r.data;
        var fields = Array.isArray(r.data.suggested_fields) ? r.data.suggested_fields : [];
        aiOut.innerHTML =
          '<div class="rf-ai-chips-head">' +
          '<span>Suggested fields from <b>' + esc(f.name) + '</b> (' + esc(r.data.analysis_mode === 'ai_and_deterministic' ? 'AI + Rules' : 'Fast Rules') + ')</span>' +
          '<button type="button" class="rf-btn rf-btn-ok rf-btn-sm" id="rf-d-apply-all">' + RF_ICONS.check + '<span>Apply All Suggestions</span></button>' +
          '</div>' +
          '<div class="rf-ai-chips">' +
          fields.map(function (sf, idx) {
            return '<div class="rf-ai-chip">' +
              '<div><div class="rf-ai-chip-lbl">' + esc(sf.label) + ' <span class="rf-badge rf-badge-info">' + esc(sf.confidence) + '</span></div>' +
              '<div class="rf-ai-chip-val">' + esc(sf.value) + '</div>' +
              '<div class="rf-ai-chip-why">' + esc(sf.reason) + '</div></div>' +
              '<button type="button" class="rf-btn rf-btn-sm" data-rf-apply-one="' + idx + '">Apply</button>' +
              '</div>';
          }).join('') +
          '</div>';
        document.getElementById('rf-d-apply-all').onclick = function () {
          fields.forEach(function (sf) { applySuggestedField(sf.field, sf.value); });
          if (lastSuggestions.extracted_text && !document.getElementById('rf-d-text').value.trim()) {
            document.getElementById('rf-d-text').value = lastSuggestions.extracted_text;
          }
          if (Array.isArray(lastSuggestions.key_topics) && lastSuggestions.key_topics.length && !document.getElementById('rf-d-topics').value.trim()) {
            document.getElementById('rf-d-topics').value = lastSuggestions.key_topics.join(', ');
          }
          if (Array.isArray(lastSuggestions.key_names) && lastSuggestions.key_names.length && !document.getElementById('rf-d-names').value.trim()) {
            document.getElementById('rf-d-names').value = lastSuggestions.key_names.join(', ');
          }
          if (Array.isArray(lastSuggestions.key_dates) && lastSuggestions.key_dates.length && !document.getElementById('rf-d-dates').value.trim()) {
            document.getElementById('rf-d-dates').value = lastSuggestions.key_dates.join(', ');
          }
          toast('Applied all AI suggestions');
        };
        aiOut.querySelectorAll('[data-rf-apply-one]').forEach(function (b) {
          b.onclick = function () {
            var sf = fields[Number(b.getAttribute('data-rf-apply-one'))];
            if (sf) { applySuggestedField(sf.field, sf.value); toast('Applied ' + sf.label); }
          };
        });
      } catch (e) {
        aiOut.innerHTML = '<div class="rf-err-banner">Could not analyze file.</div>';
      } finally {
        aiBtn.disabled = false;
        aiBtn.innerHTML = RF_ICONS.sparkles + '<span>Analyze &amp; Suggest Fields</span>';
      }
    }
    aiBtn.onclick = runAiUploadAnalysis;

    function renderDocFiles(cur) {
      var box = document.getElementById('rf-d-files');
      if (!box) return;
      var files = cur.files || [];
      box.innerHTML = files.length ? files.map(function (f) {
        return '<div class="rf-btn rf-btn-sm" style="gap:8px"><a href="' + esc(apiUrl(f.admin_url)) + '" target="_blank" style="color:inherit;text-decoration:none;display:inline-flex;align-items:center;gap:5px">' + RF_ICONS.fileText + '<span>' + esc(f.filename) + '</span></a><button type="button" class="rf-icon-del" data-del-f="' + esc(f.filename) + '" title="Delete file" style="width:22px;height:22px">' + TRASH_SVG + '</button></div>';
      }).join('') : '<span style="font-size:.78rem;color:rgb(var(--text-secondary))">No files uploaded yet.</span>';
      box.querySelectorAll('[data-del-f]').forEach(function (x) {
        x.onclick = function () {
          var fn = x.getAttribute('data-del-f');
          openConfirmModal({
            title: 'Delete File?',
            message: 'Delete file "' + fn + '" from document "' + cur.title + '"? A snapshot will remain in Change History.',
            confirmLabel: 'Delete File',
            onConfirm: async function () {
              var r = await api('/admin/api/documents/' + encodeURIComponent(cur.slug) + '/files/' + encodeURIComponent(fn), { method: 'DELETE' });
              if (r.ok && r.data.document) { cur = r.data.document; renderDocFiles(cur); toast('File deleted (change logged)'); refreshAll(false); }
            }
          });
        };
      });
      var ai = document.getElementById('rf-d-authinfo');
      if (ai) {
        ai.innerHTML = cur.authenticity_report && cur.authenticity_report.verdict
          ? '<span style="display:inline-flex;align-items:center;gap:5px;vertical-align:middle">' + RF_ICONS.shieldSm + '<b>Authenticity:</b></span> ' + esc(cur.authenticity_report.plain_language_verdict || cur.authenticity_report.verdict)
          : '';
      }
    }

    if (doc) {
      renderDocFiles(doc);
      var fIn = document.getElementById('rf-d-addfile');
      async function doDocUpload(file, force) {
        var fd = new FormData();
        fd.append('file', file);
        var r = await api('/admin/api/documents/' + encodeURIComponent(doc.slug) + '/files' + (force ? '?force=1' : ''), { method: 'POST', body: fd });
        if (r.status === 409 && !force) {
          openConfirmModal({
            title: 'Duplicate File Detected',
            message: (r.data.reason || 'This file already exists in the archive.') + ' Do you still want to upload a duplicate copy?',
            confirmLabel: 'Upload Anyway',
            primary: true,
            onConfirm: function () { return doDocUpload(file, true); },
            onCancel: function () { toast('Duplicate upload prevented', false); }
          });
          return;
        }
        if (r.ok && r.data.document) {
          doc = r.data.document;
          document.getElementById('rf-d-text').value = doc.extracted_text || '';
          document.getElementById('rf-d-sum').value = doc.summary || '';
          renderDocFiles(doc);
          toast('File uploaded & change recorded');
          refreshAll(false);
        } else toast((r.data && r.data.reason) || 'Upload failed', false);
      }
      fIn.onchange = function () { if (fIn.files[0]) { doDocUpload(fIn.files[0], false); fIn.value = ''; } };

      document.getElementById('rf-d-sum-btn').onclick = async function (ev) {
        var btn = ev.currentTarget || ev.target;
        btn.disabled = true; btn.textContent = 'Summarizing…';
        var r = await api('/admin/api/documents/' + encodeURIComponent(doc.slug) + '/summarize', { method: 'POST' });
        btn.disabled = false; btn.innerHTML = RF_ICONS.sparkles + '<span>Auto-Summarize</span>';
        if (r.ok && r.data.document) {
          doc = r.data.document;
          document.getElementById('rf-d-sum').value = doc.summary || '';
          document.getElementById('rf-d-topics').value = (doc.key_topics || []).join(', ');
          document.getElementById('rf-d-names').value = (doc.key_names || []).join(', ');
          document.getElementById('rf-d-dates').value = (doc.key_dates || []).join(', ');
          toast('Summary generated');
          refreshAll(false);
        } else toast((r.data && r.data.reason) || 'Summarization failed', false);
      };
    }

    var decodeJawiBtn = document.getElementById('rf-d-decode-jawi-btn');
    if (decodeJawiBtn) {
      decodeJawiBtn.onclick = async function () {
        var jawiEl = document.getElementById('rf-d-jawi');
        var raw = jawiEl ? jawiEl.value.trim() : '';
        if (!raw) {
          setFieldError(jawiEl, 'Enter Jawi text first to decode.');
          if (jawiEl) jawiEl.focus();
          return;
        }
        decodeJawiBtn.disabled = true;
        decodeJawiBtn.textContent = 'Decoding…';
        try {
          var res = await api('/canvas/api/jawi-preview', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ jawi_text: raw })
          });
          if (res.ok && res.data && res.data.standard_malay_rumi_text) {
            document.getElementById('rf-d-text').value = res.data.standard_malay_rumi_text;
            toast('Decoded Jawi → Standard BM Rumi');
          } else {
            toast((res.data && res.data.reason) || 'Decode failed', false);
          }
        } catch (e) {
          toast('Decode error: ' + e.message, false);
        } finally {
          decodeJawiBtn.disabled = false;
          decodeJawiBtn.innerHTML = RF_ICONS.refresh + '<span>Decode Jawi &rarr; Rumi</span>';
        }
      };
    }

    document.getElementById('rf-d-form').onsubmit = async function (ev) {
      ev.preventDefault();
      var dForm = ev.target;
      clearFormErrors(dForm);
      var titleEl = document.getElementById('rf-d-title');
      if (!titleEl.value.trim()) {
        setFieldError(titleEl, 'Document title / subject is required.');
        titleEl.focus();
        return;
      }
      var payload = {
        title: document.getElementById('rf-d-title').value,
        subject: document.getElementById('rf-d-title').value,
        group_slug: document.getElementById('rf-d-group').value,
        reference_code: document.getElementById('rf-d-ref').value,
        category: document.getElementById('rf-d-cat').value,
        year: document.getElementById('rf-d-year').value,
        script_type: document.getElementById('rf-d-script').value,
        date_created: document.getElementById('rf-d-date').value,
        origin_location: document.getElementById('rf-d-orig').value,
        author_or_source: document.getElementById('rf-d-auth').value,
        summary: document.getElementById('rf-d-sum').value,
        jawi_text: document.getElementById('rf-d-jawi').value,
        extracted_text: document.getElementById('rf-d-text').value,
        key_topics: document.getElementById('rf-d-topics').value,
        key_names: document.getElementById('rf-d-names').value,
        key_dates: document.getElementById('rf-d-dates').value,
        notes: document.getElementById('rf-d-notes').value
      };
      var r = await api(doc ? '/admin/api/documents/' + encodeURIComponent(doc.slug) : '/admin/api/documents', {
        method: doc ? 'PATCH' : 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload)
      });
      if (r.ok) {
        var savedSlug = (r.data && r.data.document && r.data.document.slug) || (doc && doc.slug);
        if (!doc && pendingInitialFile && savedSlug) {
          try {
            var fd2 = new FormData();
            fd2.append('file', pendingInitialFile);
            await api('/admin/api/documents/' + encodeURIComponent(savedSlug) + '/files?force=1', { method: 'POST', body: fd2 });
          } catch (e) {}
        }
        trackUserPref({
          event_type: 'save_document',
          category: payload.category,
          source: payload.author_or_source,
          year: payload.year,
          item_slug: savedSlug || '',
          item_title: payload.title
        });
        wrap.remove();
        toast(doc ? 'Document updated (change history recorded)' : 'Document created');
        await refreshAll(false);
      } else toast((r.data && r.data.reason) || 'Save failed', false);
    };
  }

  // ─── Maintainable Categories Manager Modal ────────────────────────────────
  function openCategoriesModal() {
    var wrap = document.createElement('div');
    wrap.className = 'rf-modal-backdrop';

    function draw() {
      var rows = state.categories.map(function (c) {
        return '<div class="rf-cat-row">' +
          '<span class="rf-cat-dot" style="background:' + esc(c.color || '#3b82f6') + '"></span>' +
          '<div style="flex:1;min-width:0"><strong>' + esc(c.name) + '</strong> <span class="rf-badge rf-badge-info">' + Number(c.document_count || 0) + ' doc(s)</span>' +
          '<div style="font-size:.76rem;color:rgb(var(--text-secondary))">' + esc(c.description || 'No description') + '</div></div>' +
          '<button type="button" class="rf-btn rf-btn-sm" data-rf-cat-edit="' + esc(c.slug) + '">' + EDIT_SVG + '<span>Edit</span></button>' +
          '<button type="button" class="rf-btn rf-btn-danger rf-btn-sm" data-rf-cat-del="' + esc(c.slug) + '">' + TRASH_SVG + '</button>' +
          '</div>';
      }).join('');

      wrap.innerHTML =
        '<div class="rf-modal"><h2 style="display:flex;align-items:center;gap:8px">' + RF_ICONS.tag + '<span>Manage Categories</span></h2>' +
        '<p style="font-size:.84rem;color:rgb(var(--text-secondary));margin:-6px 0 14px">Add, rename, or remove archival categories. Renaming automatically updates matching documents.</p>' +
        '<form id="rf-cat-add-form" class="rf-cat-add-bar">' +
        '<input class="rf-input" id="rf-cat-name" placeholder="New category name (e.g. Perjanjian)" required style="flex:1;min-width:160px"/>' +
        '<input class="rf-input" id="rf-cat-desc" placeholder="Short description (optional)" style="flex:1;min-width:160px"/>' +
        '<input type="color" id="rf-cat-color" value="#2563eb" title="Badge color" style="width:40px;height:36px;border-radius:6px;border:1px solid var(--ap-input-border);background:transparent;cursor:pointer"/>' +
        '<button type="submit" class="rf-btn rf-btn-primary rf-btn-sm">' + RF_ICONS.plus + '<span>Add</span></button>' +
        '</form>' +
        '<div class="rf-cat-list">' + (rows || '<div class="rf-empty">No categories yet.</div>') + '</div>' +
        '<div class="rf-actions" style="justify-content:flex-end;margin-top:14px"><button type="button" class="rf-btn" id="rf-cat-close">Done</button></div>' +
        '</div>';

      wrap.querySelector('#rf-cat-close').onclick = function () { wrap.remove(); };
      wrap.querySelector('#rf-cat-add-form').onsubmit = async function (ev) {
        ev.preventDefault();
        var r = await api('/admin/api/categories', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            name: wrap.querySelector('#rf-cat-name').value,
            description: wrap.querySelector('#rf-cat-desc').value,
            color: wrap.querySelector('#rf-cat-color').value
          })
        });
        if (r.ok) {
          toast('Category added');
          var cr = await api('/admin/api/categories?ts=' + Date.now());
          if (cr.ok && Array.isArray(cr.data)) state.categories = cr.data;
          draw();
          renderBody();
        } else toast((r.data && r.data.reason) || 'Failed adding category', false);
      };
      wrap.querySelectorAll('[data-rf-cat-edit]').forEach(function (b) {
        b.onclick = function () {
          var slug = b.getAttribute('data-rf-cat-edit');
          var cat = state.categories.find(function (x) { return x.slug === slug; });
          if (!cat) return;
          var newName = window.prompt('Rename category:', cat.name);
          if (!newName || !newName.trim()) return;
          var newDesc = window.prompt('Category description:', cat.description || '');
          api('/admin/api/categories/' + encodeURIComponent(slug), {
            method: 'PATCH',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ name: newName.trim(), description: newDesc == null ? cat.description : newDesc })
          }).then(async function (r) {
            if (r.ok) {
              toast('Category updated (' + (r.data.updated_documents || 0) + ' doc(s) updated)');
              await refreshAll(false);
              draw();
            } else toast((r.data && r.data.reason) || 'Update failed', false);
          });
        };
      });
      wrap.querySelectorAll('[data-rf-cat-del]').forEach(function (b) {
        b.onclick = function () {
          var slug = b.getAttribute('data-rf-cat-del');
          var cat = state.categories.find(function (x) { return x.slug === slug; });
          if (!cat) return;
          openConfirmModal({
            title: 'Delete Category "' + cat.name + '"?',
            message: 'Remove "' + cat.name + '"? Any ' + Number(cat.document_count || 0) + ' linked document(s) will keep all their files and be reassigned to "Lain-lain".',
            confirmLabel: 'Delete Category',
            onConfirm: async function () {
              var r = await api('/admin/api/categories/' + encodeURIComponent(slug) + '?reassign_to=lain_lain', { method: 'DELETE' });
              if (r.ok) {
                toast('Category deleted');
                await refreshAll(false);
                draw();
              } else toast((r.data && r.data.reason) || 'Delete failed', false);
            }
          });
        };
      });
    }

    document.body.appendChild(wrap);
    wrap.onclick = function (e) { if (e.target === wrap) wrap.remove(); };
    draw();
  }

  // ─── User Preferences & Personalization Modal ─────────────────────────────
  function openPreferencesModal() {
    var wrap = document.createElement('div');
    wrap.className = 'rf-modal-backdrop';
    var pref = (state.preferencesData && state.preferencesData.preferences) || {};
    var topCats = (pref.top_categories || []).map(function (x) { return '<span class="rf-badge rf-badge-info">' + esc(x.value) + ' (' + x.clicks + ')</span>'; }).join(' ');
    var topSrcs = (pref.top_sources || []).map(function (x) { return '<span class="rf-badge rf-badge-ok">' + esc(x.value) + ' (' + x.clicks + ')</span>'; }).join(' ');
    var topFlds = (pref.top_folders || []).map(function (x) { return '<span class="rf-badge">' + esc(x.value) + ' (' + x.clicks + ')</span>'; }).join(' ');

    wrap.innerHTML =
      '<div class="rf-modal"><h2 style="display:flex;align-items:center;gap:8px">' + RF_ICONS.sliders + '<span>My Preferences &amp; Learned Interests</span></h2>' +
      '<p style="font-size:.84rem;color:rgb(var(--text-secondary));margin:-6px 0 14px">ArkibVision learns which categories, sources, and folders you click most often, and lets you pin your own preferred items.</p>' +
      '<div class="rf-pref-learned">' +
      '<div><b>Most Clicked Categories:</b> ' + (topCats || '<span style="opacity:.7">No clicks recorded yet</span>') + '</div>' +
      '<div><b>Most Clicked Sources:</b> ' + (topSrcs || '<span style="opacity:.7">No clicks recorded yet</span>') + '</div>' +
      '<div><b>Most Clicked Folders:</b> ' + (topFlds || '<span style="opacity:.7">No clicks recorded yet</span>') + '</div>' +
      '</div>' +
      '<form id="rf-pref-form" class="rf-form-grid" style="margin-top:12px">' +
      '<div class="rf-field full"><label>Pinned Preferred Categories (comma-separated)</label><input class="rf-input" id="rf-p-cats" placeholder="e.g. Manuskrip, Surat Rasmi" value="' + esc((pref.pinned_categories || []).join(', ')) + '"/></div>' +
      '<div class="rf-field full"><label>Pinned Preferred Sources (comma-separated)</label><input class="rf-input" id="rf-p-srcs" placeholder="e.g. Arkib Negara Malaysia, Jabatan Perdana Menteri" value="' + esc((pref.pinned_sources || []).join(', ')) + '"/></div>' +
      '<div class="rf-field full"><label>Pinned Preferred Folders (comma-separated)</label><input class="rf-input" id="rf-p-flds" placeholder="e.g. Historical Manuscripts" value="' + esc((pref.pinned_folders || []).join(', ')) + '"/></div>' +
      '<div class="rf-field full"><label>Custom Interest Keywords / Tags (comma-separated)</label><input class="rf-input" id="rf-p-tags" placeholder="e.g. merdeka, jawi, perjanjian, sultan" value="' + esc((pref.custom_interests || []).join(', ')) + '"/></div>' +
      '<div class="rf-actions full" style="justify-content:space-between;margin-top:10px">' +
      '<button type="button" class="rf-btn rf-btn-danger rf-btn-sm" id="rf-pref-reset">Reset Learned History</button>' +
      '<div style="display:flex;gap:8px"><button type="button" class="rf-btn" id="rf-pref-cancel">Cancel</button><button type="submit" class="rf-btn rf-btn-primary">Save Preferences</button></div>' +
      '</div></form></div>';

    document.body.appendChild(wrap);
    wrap.onclick = function (e) { if (e.target === wrap) wrap.remove(); };
    wrap.querySelector('#rf-pref-cancel').onclick = function () { wrap.remove(); };
    wrap.querySelector('#rf-pref-reset').onclick = async function () {
      var r = await api('/admin/api/preferences/reset', { method: 'POST' });
      if (r.ok) { wrap.remove(); toast('Preferences reset'); await refreshAll(false); }
    };
    wrap.querySelector('#rf-pref-form').onsubmit = async function (ev) {
      ev.preventDefault();
      var splitCsv = function (id) {
        return wrap.querySelector(id).value.split(',').map(function (s) { return s.trim(); }).filter(Boolean);
      };
      var r = await api('/admin/api/preferences', {
        method: 'PATCH',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          pinned_categories: splitCsv('#rf-p-cats'),
          pinned_sources: splitCsv('#rf-p-srcs'),
          pinned_folders: splitCsv('#rf-p-flds'),
          custom_interests: splitCsv('#rf-p-tags')
        })
      });
      if (r.ok) { wrap.remove(); toast('Preferences saved'); await refreshAll(false); }
      else toast('Failed saving preferences', false);
    };
  }

  // ─── Before vs. After Change Detection & Revision Diff Modal ──────────────
  async function openRevisionsModal(entityType, slug, title) {
    var wrap = document.createElement('div');
    wrap.className = 'rf-modal-backdrop';
    wrap.innerHTML = '<div class="rf-modal rf-modal-wide"><h2 style="display:flex;align-items:center;gap:8px">' + RF_ICONS.clock + '<span>Change History — ' + esc(title) + '</span></h2><div class="rf-empty">Loading revision history…</div></div>';
    document.body.appendChild(wrap);
    wrap.onclick = function (e) { if (e.target === wrap) wrap.remove(); };

    var r = await api('/admin/api/revisions/' + encodeURIComponent(entityType) + '/' + encodeURIComponent(slug) + '?ts=' + Date.now());
    var revs = (r.ok && r.data && Array.isArray(r.data.revisions)) ? r.data.revisions : [];
    var selectedIdx = 0;

    function drawRev() {
      if (!revs.length) {
        wrap.innerHTML =
          '<div class="rf-modal"><h2 style="display:flex;align-items:center;gap:8px">' + RF_ICONS.clock + '<span>Change History — ' + esc(title) + '</span></h2>' +
          '<div class="rf-empty">No edits or file changes recorded for this record yet.</div>' +
          '<div class="rf-actions" style="justify-content:flex-end;margin-top:14px"><button type="button" class="rf-btn" id="rf-rev-close">Close</button></div></div>';
        wrap.querySelector('#rf-rev-close').onclick = function () { wrap.remove(); };
        return;
      }
      var cur = revs[selectedIdx] || revs[0];
      var listHtml = revs.map(function (rv, idx) {
        return '<button type="button" class="rf-rev-item' + (idx === selectedIdx ? ' active' : '') + '" data-rf-rev-idx="' + idx + '">' +
          '<div class="rf-rev-item-title">' + esc(rv.summary || rv.action) + '</div>' +
          '<div class="rf-rev-item-meta">' + esc(rv.actor || 'admin') + ' · ' + esc((rv.timestamp || '').replace('T', ' ').slice(0, 19)) + '</div>' +
          '</button>';
      }).join('');

      var detailHtml = '';
      if (cur.field_diffs && cur.field_diffs.length) {
        detailHtml += '<div class="rf-diff-section"><h4>Metadata &amp; Text Changes</h4>' +
          cur.field_diffs.map(function (fd) {
            return '<div class="rf-diff-card">' +
              '<div class="rf-diff-field-head"><strong>' + esc(fd.label || fd.field) + '</strong><span class="rf-badge ' + (fd.kind === 'added' ? 'rf-badge-ok' : fd.kind === 'removed' ? 'rf-badge-crit' : 'rf-badge-warn') + '">' + esc(fd.kind) + '</span></div>' +
              '<div class="rf-diff-cols">' +
              '<div class="rf-diff-before"><div class="rf-diff-lbl">Before</div><pre>' + esc(fd.before || '(empty)') + '</pre></div>' +
              '<div class="rf-diff-after"><div class="rf-diff-lbl">After</div><pre>' + esc(fd.after || '(empty)') + '</pre></div>' +
              '</div></div>';
          }).join('') + '</div>';
      }
      if (cur.file_diff) {
        var fd = cur.file_diff;
        detailHtml += '<div class="rf-diff-section"><h4>File / Image Change — ' + esc(fd.filename) + ' (' + esc(fd.change_kind) + ')</h4>' +
          '<div class="rf-diff-cols">' +
          '<div class="rf-diff-before"><div class="rf-diff-lbl">Before</div>' +
          (fd.is_image && fd.before_snapshot_url ? '<img class="rf-diff-img" src="' + esc(apiUrl(fd.before_snapshot_url)) + '" alt="Before"/>' : '<div class="rf-diff-placeholder">' + (fd.before_snapshot_url ? '<span style="display:inline-flex;align-items:center;gap:6px">' + RF_ICONS.fileText + '<span>Previous file snapshot saved</span></span>' : '(did not exist)') + '</div>') +
          '<div class="rf-diff-meta">' +
          (fd.before_dims ? 'Dimensions: ' + esc(fd.before_dims) + '<br/>' : '') +
          (fd.before_size != null ? 'Size: ' + fd.before_size + ' bytes<br/>' : '') +
          (fd.before_sha256 ? 'SHA-256: <code>' + esc(fd.before_sha256.slice(0, 16)) + '…</code>' : '') +
          '</div></div>' +
          '<div class="rf-diff-after"><div class="rf-diff-lbl">After</div>' +
          (fd.is_image && fd.after_snapshot_url ? '<img class="rf-diff-img" src="' + esc(apiUrl(fd.after_snapshot_url)) + '" alt="After"/>' : '<div class="rf-diff-placeholder">' + (fd.after_snapshot_url ? '<span style="display:inline-flex;align-items:center;gap:6px">' + RF_ICONS.fileText + '<span>Updated file snapshot saved</span></span>' : '(removed)') + '</div>') +
          '<div class="rf-diff-meta">' +
          (fd.after_dims ? 'Dimensions: ' + esc(fd.after_dims) + '<br/>' : '') +
          (fd.after_size != null ? 'Size: ' + fd.after_size + ' bytes<br/>' : '') +
          (fd.after_sha256 ? 'SHA-256: <code>' + esc(fd.after_sha256.slice(0, 16)) + '…</code>' : '') +
          '</div></div></div>' +
          (fd.perceptual_distance != null ? '<div style="margin-top:8px;font-size:.82rem"><b>Visual Perceptual Difference (aHash):</b> ' + fd.perceptual_distance + ' / 64 bits changed</div>' : '') +
          '</div>';
      }

      wrap.innerHTML =
        '<div class="rf-modal rf-modal-wide">' +
        '<div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:12px"><div><h2 style="margin:0;display:flex;align-items:center;gap:8px">' + RF_ICONS.clock + '<span>Before vs. After Changes — ' + esc(title) + '</span></h2><div style="font-size:.82rem;color:rgb(var(--text-secondary))">' + revs.length + ' recorded revision(s)</div></div><button type="button" class="rf-btn rf-btn-sm" id="rf-rev-close">' + RF_ICONS.close + '<span>Close</span></button></div>' +
        '<div class="rf-rev-layout"><div class="rf-rev-list">' + listHtml + '</div><div class="rf-rev-detail">' + detailHtml + '</div></div>' +
        '</div>';

      wrap.querySelector('#rf-rev-close').onclick = function () { wrap.remove(); };
      wrap.querySelectorAll('[data-rf-rev-idx]').forEach(function (b) {
        b.onclick = function () { selectedIdx = Number(b.getAttribute('data-rf-rev-idx')); drawRev(); };
      });
    }
    drawRev();
  }

  // ─── External SQL Audit Log Inspector Modal ───────────────────────────────
  function openSqlInspectModal(onDone) {
    var wrap = document.createElement('div');
    wrap.className = 'rf-modal-backdrop';
    wrap.innerHTML =
      '<div class="rf-modal"><h2 style="display:flex;align-items:center;gap:8px">' + RF_ICONS.database + '<span>Inspect External SQL / Database Audit Logs</span></h2>' +
      '<p style="font-size:.84rem;color:rgb(var(--text-secondary));margin:-6px 0 12px">Paste raw SQL queries or JSONL audit lines to scan for SQL injection, destructive queries missing WHERE, DDL schema changes, or unbounded SELECT * dumps.</p>' +
      '<div class="rf-field"><label>Actor / DB User (optional)</label><input class="rf-input" id="rf-sql-actor" value="external_db_user"/></div>' +
      '<div class="rf-field" style="margin-top:10px"><label>SQL Queries or Audit Log Lines</label><textarea class="rf-textarea" id="rf-sql-input" style="min-height:150px;font-family:monospace" placeholder="SELECT * FROM archival_profiles;\nDELETE FROM documents;\nSELECT * FROM users WHERE name = \'\' OR 1=1 UNION SELECT * FROM secrets--"></textarea></div>' +
      '<div id="rf-sql-out" style="margin-top:10px"></div>' +
      '<div class="rf-actions" style="justify-content:flex-end;margin-top:14px">' +
      '<button type="button" class="rf-btn" id="rf-sql-cancel">Close</button>' +
      '<button type="button" class="rf-btn rf-btn-primary" id="rf-sql-run">' + RF_ICONS.search + '<span>Run Rules Engine</span></button>' +
      '</div></div>';

    document.body.appendChild(wrap);
    wrap.onclick = function (e) { if (e.target === wrap) wrap.remove(); };
    wrap.querySelector('#rf-sql-cancel').onclick = function () { wrap.remove(); };
    wrap.querySelector('#rf-sql-run').onclick = async function () {
      var sqlText = wrap.querySelector('#rf-sql-input').value;
      var actor = wrap.querySelector('#rf-sql-actor').value;
      var r = await api('/admin/api/audit/inspect-sql', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ sql_log: sqlText, actor: actor })
      });
      if (!r.ok) {
        toast((r.data && r.data.reason) || 'Inspection failed', false);
        return;
      }
      state.sqlInspectResult = r.data;
      var alerts = r.data.alerts || [];
      wrap.querySelector('#rf-sql-out').innerHTML =
        '<div class="rf-audit-summary-box"><b>Scanned ' + Number(r.data.lines_analyzed || 0) + ' line(s) · Found ' + alerts.length + ' anomaly(ies) · Risk: ' + esc(r.data.risk_level) + '</b>' +
        (alerts.length ? '<ul style="margin:8px 0 0;padding-left:18px">' + alerts.map(function (a) {
          return '<li><span class="rf-badge ' + (a.severity === 'CRITICAL' || a.severity === 'HIGH' ? 'rf-badge-crit' : 'rf-badge-warn') + '">' + esc(a.severity) + '</span> <b>' + esc(a.title) + '</b> — ' + esc(a.recommended_action) + '</li>';
        }).join('') + '</ul>' : '<div style="margin-top:6px;color:#34d399;display:inline-flex;align-items:center;gap:6px">' + RF_ICONS.check + '<span>No abnormal SQL patterns found.</span></div>') +
        '</div>';
      if (onDone) onDone();
    };
  }

  function humanAuditDescription(ev) {
    var p = String(ev.path || '');
    var a = String(ev.action || '');
    if (a === 'LOGIN_OK') return 'Signed in to Admin Portal';
    if (a === 'LOGIN_FAIL') return 'Failed Admin sign-in attempt';
    if (p.indexOf('/audit/report/') !== -1) return 'Downloaded Audit Report (' + p.split('/').pop().toUpperCase() + ')';
    if (p.indexOf('/audit/inspect-sql') !== -1) return 'Ran SQL Audit Log Inspection';
    if (p.indexOf('/audit/explain') !== -1) return 'Generated AI Anomaly Explanation';
    if (p.indexOf('/revisions/scan-disk') !== -1) return 'Ran External On-Disk File Change Scan';
    if (p.indexOf('/analyze-upload') !== -1) return 'Analyzed uploaded file with AI Auto-Fill';
    if (p.indexOf('/export/') !== -1) return 'Exported document (' + p.split('/').pop().toUpperCase() + ')';
    if (p.indexOf('/categories') !== -1) {
      return a === 'CREATE' ? 'Added a new category' : a === 'DELETE' ? 'Deleted a category' : a === 'UPDATE' ? 'Updated category' : 'Viewed categories';
    }
    if (p.indexOf('/documents') !== -1) {
      if (p.indexOf('/files') !== -1) return a === 'DELETE' ? 'Removed file from document' : 'Uploaded file to document';
      return a === 'CREATE' ? 'Created archival document' : a === 'DELETE' ? 'Deleted archival document' : a === 'UPDATE' ? 'Edited archival document' : 'Browsed archival documents';
    }
    if (p.indexOf('/profiles') !== -1) {
      if (p.indexOf('/images') !== -1) return a === 'DELETE' ? 'Removed person photo' : 'Added/updated person photo';
      return a === 'CREATE' ? 'Enrolled new person' : a === 'DELETE' ? 'Deleted person profile' : a === 'UPDATE' ? 'Edited person profile' : 'Browsed enrolled people';
    }
    if (p.indexOf('/locations') !== -1) {
      return a === 'CREATE' ? 'Created archival location' : a === 'DELETE' ? 'Deleted archival location' : a === 'UPDATE' ? 'Edited archival location' : 'Browsed archival locations';
    }
    return ev.method + ' ' + p;
  }

  function changeActionBadge(action) {
    var a = String(action || '').toLowerCase();
    if (a === 'created') return '<span class="rf-badge rf-badge-ok">Created</span>';
    if (a === 'file_added') return '<span class="rf-badge rf-badge-ok">File Added</span>';
    if (a === 'deleted' || a === 'file_deleted') return '<span class="rf-badge rf-badge-crit">Deleted</span>';
    if (a === 'external_modified') return '<span class="rf-badge rf-badge-crit">Disk Changed</span>';
    if (a === 'image_edited' || a === 'file_replaced') return '<span class="rf-badge rf-badge-warn">File Replaced</span>';
    return '<span class="rf-badge rf-badge-warn">Updated</span>';
  }

  // ─── Tab 5: User Behavior Insights, Search History & Hot-Topics Graphs ────
  function renderInsights(body) {
    var bd = state.behaviorData || {};
    var sum = bd.summary || { total_events: 0, chatbot_questions: 0, search_queries: 0, item_checks: 0, hot_topic_count: 0 };
    var topics = Array.isArray(bd.hot_topics) ? bd.hot_topics : [];
    var questions = Array.isArray(bd.top_chatbot_questions) ? bd.top_chatbot_questions : [];
    var searches = Array.isArray(bd.top_searches) ? bd.top_searches : [];
    var checked = Array.isArray(bd.top_checked_items) ? bd.top_checked_items : [];
    var tools = Array.isArray(bd.tool_usage) ? bd.tool_usage : [];
    var cats = Array.isArray(bd.category_interest) ? bd.category_interest : [];
    var trend = Array.isArray(bd.daily_trend) ? bd.daily_trend : [];
    var insights = Array.isArray(bd.admin_insights) ? bd.admin_insights : [];
    var history = Array.isArray(bd.recent_history) ? bd.recent_history : [];

    // 1. Pure-SVG 7-Day Multi-Series Activity Trend Chart
    var trendSvg = (function () {
      var W = 580, H = 200, padL = 34, padR = 16, padT = 18, padB = 30;
      var plotW = W - padL - padR, plotH = H - padT - padB;
      var maxY = 4;
      trend.forEach(function (d) {
        maxY = Math.max(maxY, Number(d.chatbot || 0), Number(d.searches || 0), Number(d.item_views || 0));
      });
      var n = Math.max(trend.length, 2);
      var xPos = function (i) { return padL + (plotW * i) / (n - 1); };
      var yPos = function (v) { return padT + plotH - (plotH * v) / maxY; };
      var linePath = function (key) {
        return trend.map(function (d, i) {
          return (i === 0 ? 'M' : 'L') + xPos(i).toFixed(1) + ',' + yPos(Number(d[key] || 0)).toFixed(1);
        }).join(' ');
      };
      var areaPath = function (key) {
        if (!trend.length) return '';
        return linePath(key) + ' L' + xPos(trend.length - 1).toFixed(1) + ',' + (padT + plotH) + ' L' + xPos(0).toFixed(1) + ',' + (padT + plotH) + ' Z';
      };
      var grid = [0, 0.25, 0.5, 0.75, 1].map(function (f) {
        var y = padT + plotH * (1 - f);
        var val = Math.round(maxY * f);
        return '<line x1="' + padL + '" y1="' + y.toFixed(1) + '" x2="' + (W - padR) + '" y2="' + y.toFixed(1) + '" stroke="rgba(148,163,184,0.18)" stroke-dasharray="3,3"/>' +
          '<text x="' + (padL - 6) + '" y="' + (y + 3).toFixed(1) + '" text-anchor="end" fill="#94a3b8" font-size="10">' + val + '</text>';
      }).join('');
      var xLabels = trend.map(function (d, i) {
        return '<text x="' + xPos(i).toFixed(1) + '" y="' + (H - 8) + '" text-anchor="middle" fill="#94a3b8" font-size="10">' + esc(d.label || d.date) + '</text>';
      }).join('');
      var dots = function (key, color) {
        return trend.map(function (d, i) {
          var v = Number(d[key] || 0);
          return '<circle cx="' + xPos(i).toFixed(1) + '" cy="' + yPos(v).toFixed(1) + '" r="3.5" fill="' + color + '"><title>' + esc(d.label) + ': ' + v + '</title></circle>';
        }).join('');
      };
      return '<svg viewBox="0 0 ' + W + ' ' + H + '" class="rf-svg-chart" role="img" aria-label="7-day user activity trend">' +
        grid + xLabels +
        (trend.length ? '<path d="' + areaPath('chatbot') + '" fill="rgba(59,130,246,0.16)"/>' : '') +
        (trend.length ? '<path d="' + linePath('chatbot') + '" fill="none" stroke="#3b82f6" stroke-width="2.4"/>' : '') +
        (trend.length ? '<path d="' + linePath('searches') + '" fill="none" stroke="#f59e0b" stroke-width="2.2"/>' : '') +
        (trend.length ? '<path d="' + linePath('item_views') + '" fill="none" stroke="#10b981" stroke-width="2.2"/>' : '') +
        dots('chatbot', '#3b82f6') + dots('searches', '#f59e0b') + dots('item_views', '#10b981') +
        '</svg>';
    })();

    // 2. Pure-SVG Capability Donut Chart
    var palette = ['#3b82f6', '#8b5cf6', '#10b981', '#f59e0b', '#ec4899', '#06b6d4', '#64748b'];
    var donutHtml = (function () {
      var list = tools.length ? tools.slice(0, 7) : cats.slice(0, 7);
      var total = list.reduce(function (acc, x) { return acc + Number(x.count || 0); }, 0);
      if (!total) return '<div class="rf-empty" style="padding:28px 12px">Ask the chatbot or browse records to see interest distribution.</div>';
      var r = 56, cx = 74, cy = 74, circ = 2 * Math.PI * r, offset = 0;
      var slices = list.map(function (item, idx) {
        var frac = Number(item.count || 0) / total;
        var len = frac * circ;
        var color = palette[idx % palette.length];
        var seg = '<circle r="' + r + '" cx="' + cx + '" cy="' + cy + '" fill="transparent" stroke="' + color + '" stroke-width="20" stroke-dasharray="' + len.toFixed(2) + ' ' + (circ - len).toFixed(2) + '" stroke-dashoffset="' + (-offset).toFixed(2) + '" transform="rotate(-90 ' + cx + ' ' + cy + ')"><title>' + esc(item.name) + ': ' + item.count + '</title></circle>';
        offset += len;
        return seg;
      }).join('');
      var legend = list.map(function (item, idx) {
        var pct = Math.round((Number(item.count || 0) * 100) / total);
        return '<div class="rf-donut-leg-row"><span class="rf-cat-dot" style="background:' + palette[idx % palette.length] + '"></span><span style="flex:1">' + esc(item.name) + '</span><b>' + item.count + '</b> <span style="opacity:.7">(' + pct + '%)</span></div>';
      }).join('');
      return '<div class="rf-donut-wrap">' +
        '<svg viewBox="0 0 148 148" width="148" height="148">' + slices +
        '<text x="74" y="71" text-anchor="middle" fill="currentColor" font-size="18" font-weight="700">' + total + '</text>' +
        '<text x="74" y="87" text-anchor="middle" fill="#94a3b8" font-size="9">INTERACTIONS</text></svg>' +
        '<div class="rf-donut-legend">' + legend + '</div></div>';
    })();

    // 3. Hot Topics Horizontal Bar Chart
    var maxTopicScore = topics.length ? Math.max.apply(null, topics.map(function (t) { return Number(t.score || t.count || 1); })) : 1;
    var hotTopicsHtml = topics.length ? topics.slice(0, 10).map(function (t, idx) {
      var pct = Math.max(8, Math.round((Number(t.score || t.count || 0) / maxTopicScore) * 100));
      var barColor = palette[idx % palette.length];
      return '<div class="rf-bar-row">' +
        '<div class="rf-bar-lbl"><strong>' + esc(t.topic) + '</strong>' +
        (Number(t.recent_24h || 0) > 0 ? ' <span class="rf-badge rf-badge-warn">' + t.recent_24h + ' today</span>' : '') + '</div>' +
        '<div class="rf-bar-track"><div class="rf-bar-fill" style="width:' + pct + '%;background:' + barColor + '"></div></div>' +
        '<div class="rf-bar-val">' + Number(t.count || 0) + '×</div>' +
        '</div>';
    }).join('') : '<div class="rf-empty" style="padding:28px 12px">No hot topics captured yet. Try asking questions in the chatbot or searching in Documents/People.</div>';

    var insightCards = Array.isArray(bd.admin_insight_cards) && bd.admin_insight_cards.length
      ? bd.admin_insight_cards
      : insights.map(function (ins) {
        return { tag: 'INSIGHT', tone: 'info', headline: 'User Activity Insight', metric: '', detail: ins };
      });

    var insightCardsHtml =
      '<div class="rf-insight-grid">' +
      insightCards.map(function (c) {
        var bCls = c.tone === 'warn' ? 'rf-badge-warn' : c.tone === 'ok' ? 'rf-badge-ok' : 'rf-badge-info';
        return '<div class="rf-insight-card rf-insight-' + esc(c.tone || 'info') + '">' +
          '<div class="rf-insight-top">' +
          '<span class="rf-badge ' + bCls + '">' + esc(c.tag || 'INSIGHT') + '</span>' +
          (c.metric ? '<span class="rf-insight-metric">' + esc(c.metric) + '</span>' : '') +
          '</div>' +
          '<div class="rf-insight-head">' + esc(c.headline || '') + '</div>' +
          '<div class="rf-insight-desc">' + esc(c.detail || '') + '</div>' +
          '</div>';
      }).join('') +
      '</div>';

    body.innerHTML =
      '<div class="rf-section-head"><div><h2>User Behavior, Search History &amp; Hot Topics</h2>' +
      '<p>Analyzes what users ask in the chatbot, what they search, and which records they check most frequently — ranked with recency-weighted scoring.</p></div>' +
      '<div class="rf-head-actions">' +
      '<button type="button" class="rf-btn rf-btn-primary" id="rf-ins-refresh">' + RF_ICONS.refresh + '<span>Refresh Analytics</span></button>' +
      '</div></div>' +
      '<div class="rf-kpi-grid">' +
      '<div class="rf-kpi-card"><div class="rf-kpi-lbl">Total User Signals</div><div class="rf-kpi-val">' + Number(sum.total_events || 0) + '</div></div>' +
      '<div class="rf-kpi-card"><div class="rf-kpi-lbl">Chatbot Questions</div><div class="rf-kpi-val">' + Number(sum.chatbot_questions || 0) + '</div></div>' +
      '<div class="rf-kpi-card"><div class="rf-kpi-lbl">Admin Searches</div><div class="rf-kpi-val">' + Number(sum.search_queries || 0) + '</div></div>' +
      '<div class="rf-kpi-card"><div class="rf-kpi-lbl">Records Checked</div><div class="rf-kpi-val">' + Number(sum.item_checks || 0) + '</div></div>' +
      '<div class="rf-kpi-card"><div class="rf-kpi-lbl">Hot Topics Detected</div><div class="rf-kpi-val">' + Number(sum.hot_topic_count || 0) + '</div></div>' +
      '</div>' +
      '<div class="rf-audit-panel"><h3>' + RF_ICONS.sparkles + '<span>Actionable Admin Insights</span></h3>' + insightCardsHtml + '</div>' +
      '<div class="rf-chart-grid">' +
      '<div class="rf-audit-panel"><h3>' + RF_ICONS.trendingUp + '<span>Hot Topics &amp; Trending Keywords</span></h3><div class="rf-bar-chart">' + hotTopicsHtml + '</div></div>' +
      '<div class="rf-audit-panel"><h3>' + RF_ICONS.activity + '<span>7-Day User Activity Trend</span></h3>' +
      '<div class="rf-chart-legend"><span><i style="background:#3b82f6"></i> Chatbot Questions</span><span><i style="background:#f59e0b"></i> Searches</span><span><i style="background:#10b981"></i> Records Checked</span></div>' +
      trendSvg + '</div>' +
      '<div class="rf-audit-panel"><h3>' + RF_ICONS.sliders + '<span>Most Used AI Features &amp; Interests</span></h3>' + donutHtml + '</div>' +
      '<div class="rf-audit-panel"><h3>' + RF_ICONS.fileText + '<span>Frequently Asked in Chatbot</span></h3>' +
      (questions.length ? questions.slice(0, 8).map(function (q) {
        return '<div class="rf-alert-row"><div style="display:flex;justify-content:space-between;gap:8px;align-items:flex-start"><strong>“' + esc(q.question) + '”</strong><span class="rf-badge rf-badge-info">' + Number(q.count || 1) + '×</span></div>' +
          '<div style="font-size:.75rem;color:var(--ap-text-secondary);margin-top:4px">' + esc(q.feature || 'Chatbot') + ' · ' + esc(fmtTime(q.last_seen)) + '</div></div>';
      }).join('') : '<div style="font-size:.84rem;color:var(--ap-text-secondary)">No chatbot questions logged yet. Send any question in the LibreChat chatbox to track it here.</div>') +
      '</div></div>' +
      '<div class="rf-chart-grid">' +
      '<div class="rf-audit-panel"><h3>' + RF_ICONS.search + '<span>Top &amp; Recent Search Queries</span></h3>' +
      (searches.length ? searches.slice(0, 10).map(function (s) {
        return '<div class="rf-alert-row" style="display:flex;justify-content:space-between;align-items:center;gap:8px"><div><strong>' + esc(s.query) + '</strong> <span class="rf-badge">' + esc(s.channel) + '</span><div style="font-size:.74rem;color:var(--ap-text-secondary)">' + esc(fmtTime(s.last_seen)) + '</div></div><span class="rf-badge rf-badge-warn">' + Number(s.count || 1) + '×</span></div>';
      }).join('') : '<div style="font-size:.84rem;color:var(--ap-text-secondary)">No search history recorded yet.</div>') +
      '</div>' +
      '<div class="rf-audit-panel"><h3>' + RF_ICONS.eye + '<span>Most Frequently Checked Records</span></h3>' +
      (checked.length ? checked.slice(0, 10).map(function (it) {
        return '<div class="rf-alert-row" style="display:flex;justify-content:space-between;align-items:center;gap:8px"><div><span class="rf-badge rf-badge-info">' + esc(it.entity_type) + '</span> <strong>' + esc(it.title) + '</strong>' + (it.category ? ' <span class="rf-badge">' + esc(it.category) + '</span>' : '') + '<div style="font-size:.74rem;color:var(--ap-text-secondary)">Last checked ' + esc(fmtTime(it.last_seen)) + '</div></div><span class="rf-badge rf-badge-ok">' + Number(it.count || 1) + ' views</span></div>';
      }).join('') : '<div style="font-size:.84rem;color:var(--ap-text-secondary)">No frequently checked records yet.</div>') +
      '</div></div>' +
      '<div class="rf-audit-panel"><h3>' + RF_ICONS.clock + '<span>Recent User Search &amp; Chatbot History (' + history.length + ')</span></h3>' +
      '<div style="overflow-x:auto"><table class="rf-audit-table"><thead><tr><th>When</th><th>Channel</th><th>Topic / Query / Item</th><th>Feature</th></tr></thead><tbody>' +
      (history.length ? history.slice(0, 20).map(function (h) {
        var chLbl = h.source === 'chatbot_prompt' ? 'Chatbot Question'
          : h.source === 'chatbot_tool' ? 'Chatbot Tool (' + (h.tool_name || 'AI') + ')'
          : h.source === 'admin_search' ? 'Admin Search'
          : 'Record Check';
        var text = h.query_text || h.item_title || h.item_slug || '—';
        return '<tr><td style="white-space:nowrap">' + esc(fmtTime(h.timestamp)) + '</td><td><span class="rf-badge">' + esc(chLbl) + '</span></td><td>' + esc(text) + '</td><td>' + esc(h.feature_group || '—') + '</td></tr>';
      }).join('') : '<tr><td colspan="4" style="text-align:center;color:var(--ap-text-secondary)">No user search or chatbot history recorded yet.</td></tr>') +
      '</tbody></table></div></div>';

    document.getElementById('rf-ins-refresh').onclick = function () { refreshAll(true); };
  }

  // ─── Tab 6: Audit Management, Anomaly Detection & Change Log ──────────────
  function renderAudit(body) {
    var data = state.auditData || {};
    var snap = data.snapshot || {
      risk_level: 'LOW',
      risk_score: 0,
      total_events_analyzed: 0,
      severity_counts: {},
      rule_alerts: [],
      statistical_outliers: [],
      recent_events: []
    };
    var allRevs = data.recent_revisions || [];
    var filteredRevs = allRevs.filter(function (rv) {
      var act = String(rv.action || '').toLowerCase();
      if (state.auditChangeFilter === 'created') return act === 'created' || act === 'file_added';
      if (state.auditChangeFilter === 'updated') return act === 'metadata_edit' || act === 'canvas_ocr_edit' || act === 'image_edited' || act === 'file_replaced';
      if (state.auditChangeFilter === 'deleted') return act === 'deleted' || act === 'file_deleted';
      return true;
    });
    var sevCls = function (s) {
      return s === 'CRITICAL' || s === 'HIGH' ? 'rf-badge-crit' : s === 'MEDIUM' ? 'rf-badge-warn' : 'rf-badge-ok';
    };

    var alertCount = (snap.rule_alerts ? snap.rule_alerts.length : 0);
    var outlierCount = (snap.statistical_outliers ? snap.statistical_outliers.length : 0);
    var calloutTone = snap.risk_level === 'CRITICAL' || snap.risk_level === 'HIGH'
      ? 'rf-callout-crit'
      : snap.risk_level === 'MEDIUM'
        ? 'rf-callout-warn'
        : 'rf-callout-ok';
    var statusHeadline = (alertCount === 0 && outlierCount === 0)
      ? (RF_ICONS.check + '<span>All Clear — No Security or Access Anomalies Detected</span>')
      : (RF_ICONS.alertTriangle + '<span>' + (alertCount + outlierCount) + ' Anomaly Finding(s) Require Admin Review</span>');

    var sourceLabel = state.auditAiSource
      ? (String(state.auditAiSource).toLowerCase() === 'ollama_ai'
        ? ('Local AI' + (state.auditAiModel ? ' · ' + state.auditAiModel : ''))
        : String(state.auditAiSource).toLowerCase().indexOf('fallback') !== -1
          ? 'Rules Engine Summary (Local AI Fallback)'
          : 'Rules & Statistical Engine')
      : '';

    function renderAiAuditProse(rawText) {
      var fmtInline = function (s) {
        return esc(s).replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
      };
      var lines = String(rawText || '').split(/\r?\n/).map(function (ln) { return ln.trim(); }).filter(Boolean);
      return lines.map(function (ln) {
        if (/^#{1,4}\s+/.test(ln)) {
          return '<div class="rf-aud-ai-h">' + fmtInline(ln.replace(/^#{1,4}\s+/, '')) + '</div>';
        }
        if (/^\d+[\.\)]\s+/.test(ln) && ln.length < 90) {
          return '<div class="rf-aud-ai-h">' + fmtInline(ln) + '</div>';
        }
        if (ln.indexOf('- ') === 0 || ln.indexOf('* ') === 0 || ln.indexOf('• ') === 0) {
          return '<div class="rf-aud-ai-bullet"><span>•</span><span>' + fmtInline(ln.slice(2)) + '</span></div>';
        }
        return '<p>' + fmtInline(ln) + '</p>';
      }).join('');
    }

    var aiPanelHtml = '';
    if (state.auditAiLoading) {
      aiPanelHtml =
        '<div class="rf-aud-ai-panel" id="rf-aud-ai-panel">' +
        '<div class="rf-aud-ai-head">' +
        '<div class="rf-aud-ai-title">' + RF_ICONS.sparkles + '<span>AI Executive Assessment</span><span class="rf-badge rf-badge-info">Analyzing…</span></div>' +
        '</div>' +
        '<div class="rf-aud-ai-loading">Analyzing ' + Number(snap.total_events_analyzed || 0) + ' event(s), ' + alertCount + ' rules-engine alert(s), and ' + outlierCount + ' outlier(s) with local AI…</div>' +
        '</div>';
    } else if (state.auditAiExplanation) {
      aiPanelHtml =
        '<div class="rf-aud-ai-panel" id="rf-aud-ai-panel">' +
        '<div class="rf-aud-ai-head">' +
        '<div class="rf-aud-ai-title">' + RF_ICONS.sparkles + '<span>AI Executive Assessment</span>' +
        (sourceLabel ? '<span class="rf-badge rf-badge-info">' + esc(sourceLabel) + '</span>' : '') + '</div>' +
        '<button type="button" class="rf-btn rf-btn-sm" id="rf-aud-clear-exp">' + RF_ICONS.close + '<span>Dismiss</span></button>' +
        '</div>' +
        '<div class="rf-aud-ai-prose">' + renderAiAuditProse(state.auditAiExplanation) + '</div>' +
        '</div>';
    }

    function fmtDurHuman(msVal) {
      var n = Number(msVal || 0);
      if (n >= 1000) return (n / 1000).toFixed(1) + ' s';
      return Math.round(n) + ' ms';
    }

    function formatOutlierText(raw) {
      return String(raw || '').replace(/(\d{4,})\s*ms\b/g, function (_, num) {
        return fmtDurHuman(Number(num));
      });
    }

    function renderStructuredAnomalyBody() {
      var parts = [];
      var rules = Array.isArray(snap.rule_alerts) ? snap.rule_alerts : [];
      var outliers = Array.isArray(snap.statistical_outliers) ? snap.statistical_outliers : [];

      parts.push(
        '<div class="rf-aud-meta-strip">' +
        '<span><strong>Risk Level:</strong> <span class="rf-badge ' + sevCls(snap.risk_level) + '">' + esc(snap.risk_level) + ' · ' + Number(snap.risk_score || 0) + '/100</span></span>' +
        '<span><strong>Scope:</strong> ' + Number(snap.total_events_analyzed || 0) + ' analyzed events</span>' +
        '<span><strong>Last Checked:</strong> ' + esc(fmtTime(snap.generated_at)) + '</span>' +
        '</div>'
      );

      if (rules.length) {
        parts.push(
          '<div class="rf-aud-sec">' +
          '<div class="rf-aud-sec-head">Security &amp; Access Rules Flagged (' + rules.length + ')</div>' +
          '<div class="rf-aud-card-list">' +
          rules.map(function (a) {
            return '<div class="rf-aud-finding-card rf-aud-sev-' + esc(String(a.severity || 'MEDIUM').toLowerCase()) + '">' +
              '<div class="rf-aud-finding-top">' +
              '<span class="rf-badge ' + sevCls(a.severity) + '">' + esc(a.severity) + '</span>' +
              '<strong class="rf-aud-finding-title">' + esc(a.title || a.rule_id) + '</strong>' +
              '<code class="rf-aud-code">' + esc(a.rule_id || '') + '</code>' +
              (a.actor || a.timestamp ? '<span class="rf-aud-finding-meta">' + esc(a.actor || '') + (a.timestamp ? ' · ' + esc(fmtTime(a.timestamp)) : '') + '</span>' : '') +
              '</div>' +
              '<p class="rf-aud-finding-desc">' + esc(a.description || '') + '</p>' +
              (a.recommended_action
                ? '<div class="rf-aud-rec"><strong>Recommended Action:</strong> ' + esc(a.recommended_action) + '</div>'
                : '') +
              '</div>';
          }).join('') +
          '</div></div>'
        );
      }

      if (outliers.length) {
        var grouped = [];
        var gMap = {};
        outliers.forEach(function (o) {
          var key = String(o.metric || '') + '|' + String(o.severity || '') + '|' + String(o.explanation || '').replace(/\d+(\.\d+)?\s*ms/g, 'MS');
          if (!gMap[key]) {
            gMap[key] = { item: o, count: 1, maxVal: Number(o.observed_value || 0), maxZ: Number(o.z_score || 0) };
            grouped.push(gMap[key]);
          } else {
            gMap[key].count += 1;
            gMap[key].maxVal = Math.max(gMap[key].maxVal, Number(o.observed_value || 0));
            gMap[key].maxZ = Math.max(gMap[key].maxZ, Number(o.z_score || 0));
          }
        });

        parts.push(
          '<div class="rf-aud-sec">' +
          '<div class="rf-aud-sec-head">Behavioral &amp; Latency Outliers (' + outliers.length + ')</div>' +
          '<div class="rf-aud-card-list">' +
          grouped.map(function (g) {
            var o = g.item;
            var prettyExp = formatOutlierText(o.explanation || '');
            var epMatch = prettyExp.match(/'([^']+)'/);
            var epBadge = epMatch ? '<code class="rf-aud-code">' + esc(epMatch[1]) + '</code>' : '';
            var metricLabel = String(o.metric || 'latency_outlier').replace(/_/g, ' ');
            return '<div class="rf-aud-finding-card rf-aud-sev-' + esc(String(o.severity || 'MEDIUM').toLowerCase()) + '">' +
              '<div class="rf-aud-finding-top">' +
              '<span class="rf-badge ' + sevCls(o.severity) + '">' + esc(o.severity) + '</span>' +
              '<strong class="rf-aud-finding-title" style="text-transform:capitalize">' + esc(metricLabel) + '</strong>' +
              epBadge +
              '<span class="rf-badge rf-badge-info">Z = ' + Number(g.maxZ || o.z_score || 0).toFixed(2) + '</span>' +
              (g.count > 1 ? '<span class="rf-badge rf-badge-warn">' + g.count + '× occurrences</span>' : '') +
              '</div>' +
              '<p class="rf-aud-finding-desc">' + esc(prettyExp) + '</p>' +
              '</div>';
          }).join('') +
          '</div></div>'
        );
      }

      return '<div class="rf-aud-review-wrap">' + parts.join('') + '</div>';
    }

    var summaryBodyHtml = (alertCount > 0 || outlierCount > 0)
      ? renderStructuredAnomalyBody()
      : '<div class="rf-sum-grid">' +
        '<div class="rf-sum-cell"><span class="rf-sum-lbl">Last Checked</span><strong>' + esc(fmtTime(snap.generated_at)) + '</strong></div>' +
        '<div class="rf-sum-cell"><span class="rf-sum-lbl">Activity Monitored</span><strong>' + Number(snap.total_events_analyzed || 0) + ' event(s)</strong></div>' +
        '<div class="rf-sum-cell"><span class="rf-sum-lbl">Security Posture</span><strong><span class="rf-badge ' + sevCls(snap.risk_level) + '">' + esc(snap.risk_level) + '</span> ' + Number(snap.risk_score || 0) + '/100</strong></div>' +
        '<div class="rf-sum-cell"><span class="rf-sum-lbl">Active Protections</span><strong>CRUD Bursts · Auth · SQLi · Z-Score Outliers</strong></div>' +
        '</div>';

    function resolveRevLocation(rv) {
      var et = String(rv.entity_type || '').toLowerCase();
      var sl = String(rv.slug || '');
      if (et === 'document') {
        var d = state.documents.find(function (x) { return x.slug === sl; });
        if (d) {
          var folder = d.group || 'Unassigned';
          return { exists: true, label: 'Documents › ' + folder + (d.category ? ' · ' + d.category : ''), tab: 'documents', item: d };
        }
        return { exists: false, label: 'Removed — no longer in Documents' };
      }
      if (et === 'profile') {
        var p = state.profiles.find(function (x) { return x.slug === sl; });
        if (p) {
          var pf = p.group || 'Unassigned';
          return { exists: true, label: 'People › ' + pf, tab: 'people', item: p };
        }
        return { exists: false, label: 'Removed — no longer in People' };
      }
      if (et === 'location') {
        var l = state.locations.find(function (x) { return x.slug === sl; });
        if (l) {
          var lf = l.group || 'Unassigned';
          return { exists: true, label: 'Locations › ' + lf, tab: 'locations', item: l };
        }
        return { exists: false, label: 'Removed — no longer in Locations' };
      }
      if (et === 'category') {
        var c = state.categories.find(function (x) { return x.slug === sl; });
        if (c) return { exists: true, label: 'Documents › Manage Categories', tab: 'categories', item: c };
        return { exists: false, label: 'Removed from Categories' };
      }
      return { exists: false, label: 'Archive log' };
    }

    var diskHtml = '';
    if (state.diskScanResult) {
      var ds = state.diskScanResult;
      diskHtml = '<div class="rf-audit-panel"><h3>' + RF_ICONS.hardDrive + '<span>External On-Disk File Change Scan</span></h3>' +
        '<div style="font-size:.84rem;margin-bottom:8px">Checked <strong>' + Number(ds.checked_files || 0) + '</strong> registered files · Modified externally: <strong>' + Number(ds.modified_count || 0) + '</strong> · Missing: <strong>' + Number(ds.missing_count || 0) + '</strong></div>' +
        ((ds.findings && ds.findings.length)
          ? ds.findings.map(function (f) {
            return '<div class="rf-alert-row"><span class="rf-badge rf-badge-crit">' + esc(f.kind) + '</span> <strong>' + esc(f.label || f.path) + '</strong> <code class="rf-inline-code">' + esc(f.path) + '</code></div>';
          }).join('')
          : '<div style="font-size:.84rem;color:var(--ap-ok-fg);display:inline-flex;align-items:center;gap:6px">' + RF_ICONS.check + '<span>All registered archival files match their verified SHA-256 checksums on disk.</span></div>') +
        '</div>';
    }

    var cntCreated = allRevs.filter(function (rv) { return rv.action === 'created' || rv.action === 'file_added'; }).length;
    var cntUpdated = allRevs.filter(function (rv) { return rv.action === 'metadata_edit' || rv.action === 'canvas_ocr_edit' || rv.action === 'image_edited' || rv.action === 'file_replaced'; }).length;
    var cntDeleted = allRevs.filter(function (rv) { return rv.action === 'deleted' || rv.action === 'file_deleted'; }).length;

    body.innerHTML =
      '<div class="rf-section-head"><div><h2>Audit Management, Anomaly Inspection &amp; Change Log</h2>' +
      '<p>Tracks created, updated, and deleted items with Before/After diffs, Rules Engine anomaly detection, statistical outliers, and DOCX/PDF audit reports.</p></div>' +
      '<div class="rf-head-actions">' +
      '<button type="button" class="rf-btn" id="rf-aud-sql-btn">' + RF_ICONS.database + '<span>Inspect SQL Logs</span></button>' +
      '<button type="button" class="rf-btn" id="rf-aud-disk-btn">' + RF_ICONS.hardDrive + '<span>Scan Disk</span></button>' +
      '<a class="rf-btn" href="' + esc(apiUrl('/admin/api/audit/report/docx')) + '" download="arkib_audit_report.docx">' + RF_ICONS.download + '<span>DOCX</span></a>' +
      '<a class="rf-btn" href="' + esc(apiUrl('/admin/api/audit/report/pdf')) + '" download="arkib_audit_report.pdf">' + RF_ICONS.download + '<span>PDF</span></a>' +
      '<button type="button" class="rf-btn rf-btn-primary" id="rf-aud-explain-btn"' + (state.auditAiLoading ? ' disabled' : '') + '>' + RF_ICONS.sparkles + '<span>' + (state.auditAiLoading ? 'Analyzing with AI…' : 'AI Explain Anomalies') + '</span></button>' +
      '</div></div>' +
      '<div class="rf-kpi-grid">' +
      '<div class="rf-kpi-card"><div class="rf-kpi-lbl">Overall Risk</div><div class="rf-kpi-val"><span class="rf-badge ' + sevCls(snap.risk_level) + '" style="font-size:.86rem;padding:3px 10px">' + esc(snap.risk_level) + '</span> <span style="font-size:.88rem;color:var(--ap-text-secondary)">' + Number(snap.risk_score || 0) + '/100</span></div></div>' +
      '<div class="rf-kpi-card"><div class="rf-kpi-lbl">Events Analyzed</div><div class="rf-kpi-val">' + Number(snap.total_events_analyzed || 0) + '</div></div>' +
      '<div class="rf-kpi-card"><div class="rf-kpi-lbl">Rules Engine Alerts</div><div class="rf-kpi-val">' + alertCount + '</div></div>' +
      '<div class="rf-kpi-card"><div class="rf-kpi-lbl">Statistical Outliers</div><div class="rf-kpi-val">' + outlierCount + '</div></div>' +
      '<div class="rf-kpi-card"><div class="rf-kpi-lbl">Tracked Changes</div><div class="rf-kpi-val">' + allRevs.length + '</div></div>' +
      '</div>' +
      aiPanelHtml +
      '<div class="rf-callout ' + calloutTone + '">' +
      '<div class="rf-callout-title" style="display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap">' +
      '<div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">' + statusHeadline + '</div>' +
      '</div>' +
      summaryBodyHtml +
      '</div>' +
      diskHtml +
      '<div class="rf-audit-panel">' +
      '<div style="display:flex;justify-content:space-between;align-items:center;gap:10px;flex-wrap:wrap;margin-bottom:12px">' +
      '<h3 style="margin:0">' + RF_ICONS.clock + '<span>Data &amp; File Changes</span></h3>' +
      '<div class="rf-seg-group">' +
      '<button type="button" class="rf-seg-btn' + (state.auditChangeFilter === 'all' ? ' active' : '') + '" data-rf-ch-flt="all">All (' + allRevs.length + ')</button>' +
      '<button type="button" class="rf-seg-btn' + (state.auditChangeFilter === 'created' ? ' active' : '') + '" data-rf-ch-flt="created">Created (' + cntCreated + ')</button>' +
      '<button type="button" class="rf-seg-btn' + (state.auditChangeFilter === 'updated' ? ' active' : '') + '" data-rf-ch-flt="updated">Updated (' + cntUpdated + ')</button>' +
      '<button type="button" class="rf-seg-btn' + (state.auditChangeFilter === 'deleted' ? ' active' : '') + '" data-rf-ch-flt="deleted">Deleted (' + cntDeleted + ')</button>' +
      '</div></div>' +
      (filteredRevs.length ? filteredRevs.map(function (rv) {
        var loc = resolveRevLocation(rv);
        var locBadge = '<span class="rf-badge ' + (loc.exists ? 'rf-badge-ok' : 'rf-badge-crit') + '">' + esc(loc.label) + '</span>';
        return '<div class="rf-alert-row" style="display:flex;justify-content:space-between;align-items:center;gap:10px;flex-wrap:wrap">' +
          '<div style="flex:1;min-width:240px">' +
          '<div style="display:flex;gap:6px;align-items:center;flex-wrap:wrap">' + changeActionBadge(rv.action) + '<span class="rf-badge rf-badge-info">' + esc(rv.entity_type) + '</span><strong>' + esc(rv.title || rv.slug) + '</strong>' + locBadge + '</div>' +
          '<div style="font-size:.83rem;margin-top:5px">' + esc(rv.summary) + '</div>' +
          '<div style="font-size:.75rem;color:var(--ap-text-secondary);margin-top:3px">By <strong>' + esc(rv.actor) + '</strong> · ' + esc(fmtTime(rv.timestamp)) + '</div></div>' +
          '<div style="display:flex;gap:6px;flex-wrap:wrap">' +
          (loc.exists ? '<button type="button" class="rf-btn rf-btn-sm" data-rf-aud-goto="' + esc(rv.entity_type + '::' + rv.slug) + '">' + RF_ICONS.externalLink + '<span>Open Item</span></button>' : '') +
          '<button type="button" class="rf-btn rf-btn-sm" data-rf-aud-cmp="' + esc(rv.entity_type + '::' + rv.slug + '::' + (rv.title || rv.slug)) + '">' + RF_ICONS.search + '<span>Inspect / Compare</span></button>' +
          '</div></div>';
      }).join('') : '<div style="font-size:.84rem;color:var(--ap-text-secondary)">No changes in this filter yet. Creating, editing, or deleting any document, person, location, or category will appear here immediately.</div>') +
      '</div>' +
      '<div class="rf-audit-panel"><h3>' + RF_ICONS.alertTriangle + '<span>Rules Engine Alerts (' + alertCount + ')</span></h3>' +
      (alertCount ? snap.rule_alerts.map(function (a) {
        return '<div class="rf-alert-row">' +
          '<div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap"><span class="rf-badge ' + sevCls(a.severity) + '">' + esc(a.severity) + '</span><span class="rf-badge">' + esc(a.rule_id) + '</span><strong>' + esc(a.title) + '</strong><span style="margin-left:auto;font-size:.76rem;color:var(--ap-text-secondary)">' + esc(a.actor) + ' · ' + esc(fmtTime(a.timestamp)) + '</span></div>' +
          '<div style="font-size:.83rem;margin-top:4px">' + esc(a.description) + '</div>' +
          '<div style="font-size:.78rem;margin-top:4px;color:var(--ap-text-secondary)"><strong>Recommended Action:</strong> ' + esc(a.recommended_action) + '</div>' +
          '</div>';
      }).join('') : '<div style="font-size:.84rem;color:var(--ap-ok-fg);display:inline-flex;align-items:center;gap:6px">' + RF_ICONS.check + '<span>No suspicious CRUD bursts, login brute-force attempts, or SQL/NoSQL injection probes detected.</span></div>') +
      '</div>' +
      '<div class="rf-audit-panel"><h3>' + RF_ICONS.trendingUp + '<span>Statistical Outlier Findings (' + outlierCount + ')</span></h3>' +
      (outlierCount ? snap.statistical_outliers.map(function (o) {
        return '<div class="rf-alert-row"><span class="rf-badge ' + sevCls(o.severity) + '">' + esc(o.severity) + '</span> <strong>' + esc(o.metric) + '</strong> (Z=' + o.z_score + ') — ' + esc(o.explanation) + '</div>';
      }).join('') : '<div style="font-size:.84rem;color:var(--ap-text-secondary)">No behavioral outliers detected against current rolling baselines.</div>') +
      '</div>' +
      '<div class="rf-audit-panel"><h3>' + RF_ICONS.fileText + '<span>Recent Access &amp; CRUD Activity (' + (snap.recent_events ? snap.recent_events.length : 0) + ')</span></h3>' +
      '<div style="overflow-x:auto"><table class="rf-audit-table"><thead><tr><th>When</th><th>Actor</th><th>Action</th><th>Activity Summary</th><th>Status</th><th>Speed</th></tr></thead><tbody>' +
      (snap.recent_events && snap.recent_events.length ? snap.recent_events.slice(0, 25).map(function (ev) {
        var actCls = ev.action === 'DELETE' || ev.action === 'LOGIN_FAIL' ? 'rf-badge-crit'
          : ev.action === 'CREATE' || ev.action === 'LOGIN_OK' ? 'rf-badge-ok'
          : ev.action === 'UPDATE' ? 'rf-badge-warn' : '';
        return '<tr><td style="white-space:nowrap">' + esc(fmtTime(ev.timestamp)) + '</td><td><strong>' + esc(ev.actor) + '</strong></td><td><span class="rf-badge ' + actCls + '">' + esc(ev.action) + '</span></td><td>' + esc(humanAuditDescription(ev)) + '</td><td>' + Number(ev.status_code || 0) + '</td><td>' + Number(ev.duration_ms || 0) + ' ms</td></tr>';
      }).join('') : '<tr><td colspan="6" style="text-align:center;color:var(--ap-text-secondary)">No audit events recorded yet.</td></tr>') +
      '</tbody></table></div></div>';

    var clrExpBtn = document.getElementById('rf-aud-clear-exp');
    if (clrExpBtn) {
      clrExpBtn.onclick = function () {
        state.auditAiExplanation = '';
        state.auditAiSource = '';
        state.auditAiModel = '';
        renderAudit(body);
      };
    }
    body.querySelectorAll('[data-rf-ch-flt]').forEach(function (b) {
      b.onclick = function () {
        state.auditChangeFilter = b.getAttribute('data-rf-ch-flt');
        renderAudit(body);
      };
    });
    document.getElementById('rf-aud-explain-btn').onclick = async function () {
      if (state.auditAiLoading) return;
      state.auditAiLoading = true;
      renderAudit(body);
      var loadingBox = document.getElementById('rf-aud-ai-panel');
      if (loadingBox) loadingBox.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
      try {
        var r = await api('/admin/api/audit/explain', { method: 'POST' });
        if (r.ok && r.data && r.data.explanation) {
          state.auditAiExplanation = String(r.data.explanation);
          state.auditAiSource = r.data.source || 'ai';
          state.auditAiModel = r.data.model || '';
          toast(state.auditAiSource === 'ollama_ai' ? 'AI anomaly analysis complete' : 'Rules engine anomaly explanation ready');
        } else {
          toast((r.data && r.data.reason) || 'Failed explaining anomalies', false);
        }
      } catch (err) {
        toast('Error analyzing anomalies: ' + (err && err.message ? err.message : 'network error'), false);
      } finally {
        state.auditAiLoading = false;
        renderAudit(body);
        var doneBox = document.getElementById('rf-aud-ai-panel');
        if (doneBox) doneBox.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
      }
    };
    document.getElementById('rf-aud-sql-btn').onclick = function () {
      openSqlInspectModal(function () { refreshAll(false); });
    };
    document.getElementById('rf-aud-disk-btn').onclick = async function (ev) {
      var btn = ev.currentTarget;
      btn.disabled = true;
      btn.textContent = 'Scanning…';
      var r = await api('/admin/api/revisions/scan-disk', { method: 'POST' });
      btn.disabled = false;
      btn.innerHTML = RF_ICONS.hardDrive + '<span>Scan Disk</span>';
      if (r.ok && r.data) {
        state.diskScanResult = r.data;
        toast('Disk scan complete (' + Number(r.data.modified_count || 0) + ' modified)');
        renderAudit(body);
      } else toast('Disk scan failed', false);
    };
    body.querySelectorAll('[data-rf-aud-goto]').forEach(function (b) {
      b.onclick = function () {
        var parts = b.getAttribute('data-rf-aud-goto').split('::');
        var et = parts[0], sl = parts[1];
        if (et === 'document') {
          var d = state.documents.find(function (x) { return x.slug === sl; });
          state.tab = 'documents';
          state.selectedDocGroup = 'all';
          state.docCategoryFilter = 'all';
          state.docSourceFilter = 'all';
          state.search = '';
          render();
          if (d) openDocumentModal(d);
        } else if (et === 'profile') {
          var p = state.profiles.find(function (x) { return x.slug === sl; });
          state.tab = 'people';
          state.selectedGroup = 'all';
          state.search = '';
          render();
          if (p) openPersonModal(p);
        } else if (et === 'location') {
          var l = state.locations.find(function (x) { return x.slug === sl; });
          state.tab = 'locations';
          state.selectedLocGroup = 'all';
          state.search = '';
          render();
          if (l) openLocationModal(l);
        } else if (et === 'category') {
          state.tab = 'documents';
          render();
          openCategoriesModal();
        }
      };
    });
    body.querySelectorAll('[data-rf-aud-cmp]').forEach(function (b) {
      b.onclick = function () {
        var parts = b.getAttribute('data-rf-aud-cmp').split('::');
        openRevisionsModal(parts[0], parts[1], parts[2] || parts[1]);
      };
    });
  }

  // ─── Tab 5: System Monitor, File Integrity & Conservation Lab ─────────────
  function fmtUp(s) {
    var h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = s % 60;
    return h > 0 ? h + 'h ' + m + 'm' : m > 0 ? m + 'm ' + sec + 's' : sec + 's';
  }
  function dmgBadge(lvl) {
    var cls = lvl === 'heavy' ? 'rf-badge-crit' : (lvl === 'medium' || lvl === 'light') ? 'rf-badge-warn' : 'rf-badge-ok';
    return '<span class="rf-badge ' + cls + '">' + esc(lvl || 'none') + '</span>';
  }

  function renderSystem(body) {
    var d = state.health || {};
    var res = d.resources || {}, svc = d.services || {}, wl = d.workload || {};
    var st = d.status || 'CHECKING';
    var badgeCls = st === 'CRITICAL_OVERLOAD' ? 'rf-badge-crit' : st === 'WARNING' ? 'rf-badge-warn' : 'rf-badge-ok';
    var abn = d.abnormalities || [];
    var acts = d.recommended_actions || [];

    var intgHtml = '';
    if (state.integrity) {
      var j = state.integrity;
      var ok = j.integrity_status === 'VERIFIED_INTACT';
      intgHtml = '<div class="rf-box"><h3>' + RF_ICONS.shieldSm + '<span>File Integrity Check</span><span class="rf-badge ' + (ok ? 'rf-badge-ok' : 'rf-badge-crit') + '">' + esc(fmtHealthStatus(j.integrity_status)) + '</span></h3>' +
        '<p style="margin:0;color:var(--ap-text-secondary)">Scanned: <strong>' + (j.total_files_scanned || 0) + '</strong> · Verified intact: <strong>' + (j.verified_intact_count || 0) + '</strong> · Newly indexed: <strong>' + (j.newly_indexed_count || 0) + '</strong> · Corrupted: <strong>' + (j.corrupted_count || 0) + '</strong> · Missing: <strong>' + (j.missing_count || 0) + '</strong> · Duplicate groups: <strong>' + (j.duplicate_groups_count || 0) + '</strong></p></div>';
    }

    var cpuPrimary = res.cpu_usage_pct != null ? res.cpu_usage_pct + '%' : '—';
    var ramPrimary = res.ram_usage_pct != null ? res.ram_usage_pct + '%' : '—';
    var ramSub = res.ram_usage_pct != null ? (res.ram_used_gb + ' / ' + res.ram_total_gb + ' GB used') : 'Waiting for telemetry';
    var diskPrimary = res.disk_used_pct != null ? res.disk_used_pct + '%' : '—';
    var diskSub = res.disk_used_pct != null ? (res.disk_available_gb + ' GB free') : 'Waiting for telemetry';
    var srvPrimary = res.server_process_ram_mb != null ? (res.server_process_ram_mb + ' MB') : '—';
    var srvSub = res.server_process_ram_mb != null ? ('Uptime ' + fmtUp(d.uptime_seconds || 0)) : 'Process memory';
    var aiPrimary = svc.ollama_reachable ? 'Online' : 'Offline';
    var aiSub = svc.ollama_reachable ? (svc.ollama_ping_ms + ' ms ping') : 'Local Ollama unreachable';
    var wlPrimary = (wl.total_requests || 0) + ' req';
    var wlSub = 'Avg ' + (wl.avg_latency_ms || 0) + ' ms · ' + (wl.in_flight_requests || 0) + ' active';

    body.innerHTML =
      '<div class="rf-section-head"><div><h2>System Health, File Integrity &amp; Conservation Lab</h2><p>Monitor live server performance, detect overload abnormalities, verify archive checksums, and enhance archival scans.</p></div>' +
      '<div class="rf-head-actions"><span class="rf-badge ' + badgeCls + '" style="font-size:.78rem;padding:5px 12px">' + esc(fmtHealthStatus(st)) + '</span></div></div>' +
      '<div class="rf-tel-grid">' +
      '<div class="rf-tel-card"><span class="rf-tel-lbl">CPU Usage</span><strong class="rf-tel-val">' + esc(cpuPrimary) + '</strong><span class="rf-tel-sub">Host processor load</span></div>' +
      '<div class="rf-tel-card"><span class="rf-tel-lbl">System Memory</span><strong class="rf-tel-val">' + esc(ramPrimary) + '</strong><span class="rf-tel-sub">' + esc(ramSub) + '</span></div>' +
      '<div class="rf-tel-card"><span class="rf-tel-lbl">Storage Disk</span><strong class="rf-tel-val">' + esc(diskPrimary) + '</strong><span class="rf-tel-sub">' + esc(diskSub) + '</span></div>' +
      '<div class="rf-tel-card"><span class="rf-tel-lbl">Server Process</span><strong class="rf-tel-val">' + esc(srvPrimary) + '</strong><span class="rf-tel-sub">' + esc(srvSub) + '</span></div>' +
      '<div class="rf-tel-card"><span class="rf-tel-lbl">Local Vision AI</span><strong class="rf-tel-val">' + esc(aiPrimary) + '</strong><span class="rf-tel-sub">' + esc(aiSub) + '</span></div>' +
      '<div class="rf-tel-card"><span class="rf-tel-lbl">Workload</span><strong class="rf-tel-val">' + esc(wlPrimary) + '</strong><span class="rf-tel-sub">' + esc(wlSub) + '</span></div>' +
      '</div>' +
      '<div class="rf-box"><h3>' + RF_ICONS.alertTriangle + '<span>Abnormalities &amp; Recommended Actions</span></h3>' +
      (abn.length ? '<ul>' + abn.map(function (a) { return '<li><strong>[' + esc(a.severity) + '] ' + esc(a.component) + ':</strong> ' + fmtInlineCode(a.detail) + '</li>'; }).join('') + '</ul>' : '<div style="color:var(--ap-ok-fg);font-weight:500;display:inline-flex;align-items:center;gap:6px">' + RF_ICONS.check + '<span>No abnormalities or overload detected.</span></div>') +
      (acts.length ? '<ul style="margin-top:8px">' + acts.map(function (x) { return '<li>' + fmtInlineCode(x) + '</li>'; }).join('') + '</ul>' : '') + '</div>' +
      '<div class="rf-actions" style="margin-top:14px">' +
      '<button type="button" class="rf-btn" id="rf-sys-ref">' + RF_ICONS.refresh + '<span>Refresh Telemetry</span></button>' +
      '<button type="button" class="rf-btn" id="rf-sys-clr">' + TRASH_SVG + '<span>Clear Temp Image Cache</span></button>' +
      '<button type="button" class="rf-btn rf-btn-primary" id="rf-sys-intg">' + RF_ICONS.shieldSm + '<span>Verify Archive Integrity</span></button>' +
      '</div>' + intgHtml +
      '<div class="rf-box" style="margin-top:18px"><h3>' + RF_ICONS.image + '<span>Archival Image Quality, Damage &amp; Enhancement Lab</span></h3>' +
      '<p style="color:var(--ap-text-secondary);margin:0 0 12px">Upload a photo or manuscript scan to inspect quality, damage, and authenticity, or upscale and restore clarity with side-by-side Before vs. After comparison.</p>' +
      '<label class="rf-upload-dropzone" id="rf-lab-drop" for="rf-lab-file">' +
      RF_ICONS.uploadLg +
      '<strong>' + (state.labFileName ? esc(state.labFileName) : 'Drop a photo or manuscript scan here, or click to browse') + '</strong>' +
      '<span>' + (state.labFile && state.labFile.size ? (Math.max(1, Math.round(state.labFile.size / 1024)) + ' KB · Click or drop another image to replace') : 'Supports JPG, PNG, WEBP, BMP · 100% local processing') + '</span>' +
      '<input id="rf-lab-file" type="file" accept=".jpg,.jpeg,.png,.webp,.bmp" style="display:none"/>' +
      '</label>' +
      '<div class="rf-action-bar">' +
      '<div class="rf-action-bar-group">' +
      '<select class="rf-filter-select" id="rf-lab-mode" style="max-width:320px" aria-label="Enhancement mode">' +
      '<option value="face_restore"' + (state.labMode === 'face_restore' ? ' selected' : '') + '>Portrait Face Restoration (YuNet + Real-ESRGAN + CodeFormer)</option>' +
      '<option value="jawi_manuscript"' + (state.labMode === 'jawi_manuscript' ? ' selected' : '') + '>Jawi Manuscript Enhancement (5-Step Titik-Safe)</option>' +
      '<option value="ai_upscale_4x"' + (state.labMode === 'ai_upscale_4x' ? ' selected' : '') + '>AI Upscale 4× (Real-ESRGAN Neural SR)</option>' +
      '<option value="ai_upscale_2x"' + (state.labMode === 'ai_upscale_2x' ? ' selected' : '') + '>AI Upscale 2× (Real-ESRGAN Fast SR)</option>' +
      '<option value="ai_upscale_anime"' + (state.labMode === 'ai_upscale_anime' ? ' selected' : '') + '>AI Upscale 4× (Illustrations / Logos / Graphics)</option>' +
      '<option value="auto"' + (state.labMode === 'auto' ? ' selected' : '') + '>Auto Archival Restore</option>' +
      '<option value="manuscript_ocr"' + (state.labMode === 'manuscript_ocr' ? ' selected' : '') + '>Manuscript OCR Boost</option>' +
      '<option value="deyellow_restore"' + (state.labMode === 'deyellow_restore' ? ' selected' : '') + '>De-Yellow &amp; Paper Restore</option>' +
      '<option value="contrast_lighting"' + (state.labMode === 'contrast_lighting' ? ' selected' : '') + '>Lighting &amp; Contrast Fix</option>' +
      '<option value="denoise_sharpen"' + (state.labMode === 'denoise_sharpen' ? ' selected' : '') + '>Crisp Sharpen</option>' +
      '</select>' +
      '</div>' +
      '<div class="rf-action-bar-group">' +
      (state.labFile ? '<button type="button" class="rf-btn rf-btn-danger" id="rf-lab-clr">' + TRASH_SVG + '<span>Clear</span></button>' : '') +
      '<button type="button" class="rf-btn" id="rf-lab-ana">' + RF_ICONS.search + '<span>Analyze Quality &amp; Damage</span></button>' +
      '<button type="button" class="rf-btn" id="rf-lab-enh">' + RF_ICONS.sparkles + '<span>Enhance Image</span></button>' +
      '</div></div>' +
      '<div id="rf-lab-stage"></div>' +
      '<div id="rf-lab-out">' + state.labHtml + '</div></div>';

    function renderLabStage() {
      var stageEl = document.getElementById('rf-lab-stage');
      if (!stageEl) return;
      if (!state.labPreviewUrl) {
        stageEl.innerHTML = '';
        return;
      }
      var sizeKb = state.labFile && state.labFile.size ? ' (' + Math.max(1, Math.round(state.labFile.size / 1024)) + ' KB)' : '';
      if (state.labEnhancedUrl) {
        var meta = state.labEnhancedMeta || {};
        var bq = meta.before_quality || {};
        var aq = meta.after_quality || {};
        stageEl.innerHTML =
          '<div class="rf-lab-compare-wrap">' +
          '<div class="rf-lab-compare-head">' +
          '<div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">' +
          '<span class="rf-badge rf-badge-ok">Enhanced (' + esc(meta.mode || state.labMode || 'auto') + ')</span>' +
          (meta.upscale_engine ? '<span class="rf-badge rf-badge-info">' + esc(meta.upscale_engine) + '</span>' : '') +
          (meta.before_dimensions && meta.after_dimensions
            ? '<span class="rf-badge rf-badge-ok">' + esc(meta.before_dimensions) + ' → ' + esc(meta.after_dimensions) + '</span>'
            : '') +
          (bq.overall_score != null && aq.overall_score != null
            ? '<span class="rf-badge rf-badge-info">Quality: ' + esc(bq.overall_score) + ' → ' + esc(aq.overall_score) + '/100</span>'
            : '') +
          (bq.readability && aq.readability
            ? '<span class="rf-badge rf-badge-info">Readability: ' + esc(bq.readability.score) + ' → ' + esc(aq.readability.score) + '</span>'
            : '') +
          '</div>' +
          '<a class="rf-btn rf-btn-sm" href="' + esc(state.labEnhancedUrl) + '" download="enhanced_' + esc(state.labFileName || 'image.png') + '">' + RF_ICONS.download + '<span>Download Enhanced</span></a>' +
          '</div>' +
          '<div class="rf-lab-compare-grid">' +
          '<div class="rf-lab-img-card">' +
          '<div class="rf-lab-img-head"><span class="rf-badge rf-badge-warn">Before · Original</span><span class="rf-lab-img-name">' + esc(state.labFileName) + (meta.before_dimensions ? ' · ' + esc(meta.before_dimensions) : '') + esc(sizeKb) + '</span></div>' +
          '<div class="rf-lab-img-frame"><img src="' + esc(state.labPreviewUrl) + '" id="rf-lab-before-img" alt="Original uploaded image"/></div>' +
          '</div>' +
          '<div class="rf-lab-img-card rf-lab-img-card-after">' +
          '<div class="rf-lab-img-head"><span class="rf-badge rf-badge-ok">After · Enhanced</span><span class="rf-lab-img-name">' + esc(meta.mode || state.labMode || 'auto') + (meta.after_dimensions ? ' · ' + esc(meta.after_dimensions) : '') + '</span></div>' +
          '<div class="rf-lab-img-frame"><img src="' + esc(state.labEnhancedUrl) + '" id="rf-lab-after-img" alt="Enhanced image"/></div>' +
          '</div>' +
          '</div></div>';
        var labGallery = [
          { src: state.labPreviewUrl, title: 'Before · Original', subtitle: 'Enhancement Lab', filename: state.labFileName || '', fields: meta.before_dimensions ? [{ label: 'Dimensions', value: meta.before_dimensions }] : [] },
          { src: state.labEnhancedUrl, title: 'After · Enhanced', subtitle: 'Mode: ' + (meta.mode || state.labMode || 'auto'), filename: state.labFileName || '', fields: meta.after_dimensions ? [{ label: 'Dimensions', value: meta.after_dimensions }] : [] }
        ];
        var bImg = document.getElementById('rf-lab-before-img');
        if (bImg) bImg.onclick = function () { openViewer(state.labPreviewUrl, { gallery: labGallery, index: 0 }); };
        var aImg = document.getElementById('rf-lab-after-img');
        if (aImg) aImg.onclick = function () { openViewer(state.labEnhancedUrl, { gallery: labGallery, index: 1 }); };
      } else {
        stageEl.innerHTML =
          '<div class="rf-lab-single-wrap">' +
          '<div class="rf-lab-img-card">' +
          '<div class="rf-lab-img-head"><span class="rf-badge rf-badge-info">Uploaded Original</span><span class="rf-lab-img-name">' + esc(state.labFileName) + esc(sizeKb) + '</span></div>' +
          '<div class="rf-lab-img-frame"><img src="' + esc(state.labPreviewUrl) + '" id="rf-lab-orig-img" alt="Uploaded image preview"/></div>' +
          '</div></div>';
        var oImg = document.getElementById('rf-lab-orig-img');
        if (oImg) oImg.onclick = function () { openViewer(state.labPreviewUrl, { title: 'Uploaded Original', subtitle: 'Enhancement Lab', filename: state.labFileName || '' }); };
      }
    }
    renderLabStage();

    function applyLabFile(f) {
      if (!f) return;
      if (state.labPreviewUrl) {
        try { URL.revokeObjectURL(state.labPreviewUrl); } catch (_) {}
      }
      state.labFile = f;
      state.labFileName = f.name || 'uploaded-image.jpg';
      state.labPreviewUrl = URL.createObjectURL(f);
      state.labEnhancedUrl = '';
      state.labEnhancedMeta = null;
      state.labHtml = '';
      renderSystem(body);
    }

    document.getElementById('rf-lab-file').onchange = function (e) {
      var f = e.target.files && e.target.files[0];
      if (f) applyLabFile(f);
    };
    var labDrop = document.getElementById('rf-lab-drop');
    if (labDrop) {
      labDrop.ondragover = function (e) { e.preventDefault(); labDrop.classList.add('dragover'); };
      labDrop.ondragleave = function () { labDrop.classList.remove('dragover'); };
      labDrop.ondrop = function (e) {
        e.preventDefault();
        labDrop.classList.remove('dragover');
        var f = e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0];
        if (f && (!f.type || f.type.indexOf('image/') === 0)) applyLabFile(f);
        else toast('Drop a valid JPG, PNG, WEBP, or BMP image', false);
      };
    }
    document.getElementById('rf-lab-mode').onchange = function (e) {
      state.labMode = e.target.value;
    };
    var labClr = document.getElementById('rf-lab-clr');
    if (labClr) {
      labClr.onclick = function () {
        if (state.labPreviewUrl) {
          try { URL.revokeObjectURL(state.labPreviewUrl); } catch (_) {}
        }
        state.labFile = null;
        state.labFileName = '';
        state.labPreviewUrl = '';
        state.labEnhancedUrl = '';
        state.labEnhancedMeta = null;
        state.labHtml = '';
        renderSystem(body);
      };
    }

    document.getElementById('rf-sys-ref').onclick = async function () {
      var r = await api('/admin/api/system/health?ts=' + Date.now());
      if (r.ok) { state.health = r.data; renderSystem(body); toast('Telemetry refreshed'); }
    };
    document.getElementById('rf-sys-intg').onclick = async function () {
      var r = await api('/admin/api/system/integrity', { method: 'POST' });
      if (r.ok) { state.integrity = r.data; renderSystem(body); toast('Integrity check complete'); }
    };
    document.getElementById('rf-sys-clr').onclick = async function () {
      var r = await api('/admin/api/system/clear-cache', { method: 'POST' });
      if (r.ok) { toast('Cleared ' + (r.data.removed_files || 0) + ' temp file(s)'); refreshAll(false); }
    };
    document.getElementById('rf-lab-ana').onclick = async function () {
      var f = state.labFile || (document.getElementById('rf-lab-file').files && document.getElementById('rf-lab-file').files[0]);
      if (!f) { toast('Choose an image first', false); return; }
      var fd = new FormData(); fd.append('image', f);
      document.getElementById('rf-lab-out').innerHTML = '<div style="margin-top:10px;color:var(--ap-text-secondary)">Analyzing quality, damage &amp; authenticity…</div>';
      var r = await api('/admin/api/conservation/analyze', { method: 'POST', body: fd });
      if (!r.ok) { toast(r.data.reason || 'Analysis failed', false); return; }
      var j = r.data, q = j.image_quality || {}, dm = j.damage_assessment || {}, au = j.authenticity_summary || {};
      var sugg = (j.conservation_healing_suggestions || []).map(function (s) {
        return '<li><strong>' + esc(s.treatment) + '</strong> (' + dmgBadge(s.severity) + '): ' + (s.actions || []).map(esc).join(' ') + '</li>';
      }).join('');
      var riskCls = au.fraud_risk === 'HIGH' ? 'rf-badge-crit' : au.fraud_risk === 'MEDIUM' ? 'rf-badge-warn' : 'rf-badge-ok';
      var wp = au.watermark_and_provenance || {}, js = au.jpeg_structure || {}, px = au.pixel_forensics || {}, va = au.visual_forensic_audit || {};
      var sigHtml = (au.forensic_signals || []).length
        ? '<ul style="margin:6px 0 0 18px">' + au.forensic_signals.map(function (s) { return '<li>' + esc(s) + '</li>'; }).join('') + '</ul>'
        : '';
      var authHtml = au.verdict
        ? '<div class="rf-box" style="margin-top:4px;padding:12px">' +
          '<div><strong>Deep Authenticity &amp; Watermark Check:</strong> <span class="rf-badge ' + riskCls + '">' + esc(au.fraud_risk) + ' Risk</span> <strong>' + esc(au.verdict) + '</strong></div>' +
          (au.plain_language_verdict ? '<div style="margin-top:4px">' + esc(au.plain_language_verdict) + '</div>' : '') +
          '<div style="font-size:.76rem;color:var(--ap-text-secondary);margin-top:6px">' +
          'Camera EXIF: <strong>' + (au.camera_exif_present ? 'Present' : 'Missing') + '</strong> · ' +
          'C2PA: <strong>' + (au.c2pa_present ? 'Present' : 'None') + '</strong> · ' +
          'Visible Watermark: <strong>' + esc(wp.visible_watermark_detected || (va.visible_watermark || 'none')) + '</strong>' +
          (js.is_bare_stripped_jpeg ? ' · <strong style="color:var(--ap-warn-fg)">Bare Stripped JPEG (0 APP/EXIF headers)</strong>' : '') +
          (px.ela_p95_to_median_ratio != null ? ' · ELA ratio: <strong>' + px.ela_p95_to_median_ratio + '</strong> · Noise CV: <strong>' + px.noise_variation_cv + '</strong> · 8×8 Blockiness: <strong>' + px.jpeg_blockiness_ratio + '</strong>' : '') +
          '</div>' + sigHtml + '</div>'
        : '';
      state.labHtml =
        '<div style="display:grid;gap:8px;margin-top:12px">' +
        '<div><strong>Image Quality:</strong> <strong>' + (q.overall_score || 0) + '/100 (' + esc(q.overall_grade) + ')</strong> · Resolution: ' + (q.resolution ? q.resolution.width + '×' + q.resolution.height : '') + ' · Lighting: ' + (q.lighting ? q.lighting.score + '/100 (' + esc(q.lighting.condition) + ')' : '') + ' · Readability: ' + (q.readability ? q.readability.score + '/100' : '') + '</div>' +
        '<div><strong>Damage (Overall ' + dmgBadge(dm.overall_severity) + '):</strong> Tear ' + dmgBadge(dm.tear && dm.tear.level) + ' · Faded ' + dmgBadge(dm.faded && dm.faded.level) + ' · Mold ' + dmgBadge(dm.mold && dm.mold.level) + ' · Aging ' + dmgBadge(dm.aging && dm.aging.level) + '</div>' +
        authHtml +
        '<div><strong>Conservation &amp; Healing Recommendations:</strong><ul>' + sugg + '</ul></div></div>';
      document.getElementById('rf-lab-out').innerHTML = state.labHtml;
    };
    document.getElementById('rf-lab-enh').onclick = async function () {
      var f = state.labFile || (document.getElementById('rf-lab-file').files && document.getElementById('rf-lab-file').files[0]);
      if (!f) { toast('Choose an image first', false); return; }
      var fd = new FormData();
      fd.append('image', f);
      state.labMode = document.getElementById('rf-lab-mode').value;
      fd.append('mode', state.labMode);
      var enhBtn = document.getElementById('rf-lab-enh');
      enhBtn.disabled = true;
      document.getElementById('rf-lab-out').innerHTML = '<div style="margin-top:10px;color:var(--ap-text-secondary)">Enhancing image clarity…</div>';
      try {
        var r = await api('/admin/api/conservation/enhance', { method: 'POST', body: fd });
        if (!r.ok) {
          toast((r.data && r.data.reason) || 'Enhancement failed', false);
          document.getElementById('rf-lab-out').innerHTML = '';
          return;
        }
        var j = r.data;
        state.labEnhancedUrl = j.admin_preview_url ? apiUrl(j.admin_preview_url) + '?ts=' + Date.now() : '';
        state.labEnhancedMeta = j;
        state.labHtml = '';
        renderLabStage();
        document.getElementById('rf-lab-out').innerHTML = '';
        toast('Image enhanced — compare Before vs. After side-by-side');
      } finally {
        enhBtn.disabled = false;
      }
    };
  }

  // ─── Tab 6: Test Face Recognition (Upload, Drag & Drop, or Clipboard Paste) ─
  function guessExtFromMime(mime) {
    var m = String(mime || '').toLowerCase();
    if (m.indexOf('jpeg') !== -1 || m.indexOf('jpg') !== -1) return 'jpg';
    if (m.indexOf('webp') !== -1) return 'webp';
    if (m.indexOf('bmp') !== -1) return 'bmp';
    return 'png';
  }

  function setTestFaceFile(blobOrFile, label) {
    if (!blobOrFile) return;
    if (state.testPreview) {
      try { URL.revokeObjectURL(state.testPreview); } catch (e) {}
    }
    var fname = (blobOrFile.name && /\.(jpe?g|png|webp|bmp)$/i.test(blobOrFile.name))
      ? blobOrFile.name
      : ((label || 'pasted-image') + '.' + guessExtFromMime(blobOrFile.type));
    state.testFile = blobOrFile;
    state.testFileName = fname;
    state.testPreview = URL.createObjectURL(blobOrFile);
    state.testResultHtml = '';
    state.testUnrecognized = false;
    state.testEnrollSlug = '';
    if (state.open && state.authed && state.tab === 'test') {
      var body = document.getElementById('rf-main-body');
      if (body) renderTestFace(body);
    }
  }

  function clearTestFaceFile() {
    if (state.testPreview) {
      try { URL.revokeObjectURL(state.testPreview); } catch (e) {}
    }
    state.testFile = null;
    state.testFileName = '';
    state.testPreview = '';
    state.testResultHtml = '';
    state.testUnrecognized = false;
    state.testEnrollSlug = '';
    var body = document.getElementById('rf-main-body');
    if (body && state.tab === 'test') renderTestFace(body);
  }

  function renderTestEnrollPrompt(container, body) {
    if (!container) return;
    if (!state.testUnrecognized || !state.testFile) {
      container.innerHTML = '';
      return;
    }
    var fq = (state.testEnrollFilter || '').trim().toLowerCase();
    var sortedProfiles = state.profiles.slice().sort(function (a, b) {
      return String(a.identity || '').localeCompare(String(b.identity || ''));
    });
    var filteredProfiles = sortedProfiles.filter(function (p) {
      return !fq || (String(p.identity || '') + ' ' + String(p.group || '')).toLowerCase().indexOf(fq) !== -1;
    });
    var selectedProfile = state.profiles.find(function (p) { return p.slug === state.testEnrollSlug; });
    var grpOpts = '<option value=""' + (!state.testEnrollNewGroup ? ' selected' : '') + '>Unassigned</option>' +
      state.peopleGroups.map(function (g) {
        var gs = String(g.slug || '').toLowerCase();
        return '<option value="' + esc(gs) + '"' + (state.testEnrollNewGroup === gs ? ' selected' : '') + '>' + esc(g.name) + '</option>';
      }).join('');

    var existingHtml =
      '<div class="rf-search-wrap" style="max-width:100%">' +
      '<span class="rf-search-ico">' + RF_ICONS.search + '</span>' +
      '<input class="rf-search-input" id="rf-te-filter" type="search" placeholder="Filter existing people (or click a name below)…" value="' + esc(state.testEnrollFilter) + '"/>' +
      '</div>' +
      '<div class="rf-pick-list">' +
      (filteredProfiles.length ? filteredProfiles.map(function (p) {
        var av = p.images && p.images[0]
          ? '<img class="rf-pick-av" src="' + esc(apiUrl(p.images[0].url)) + '" alt="' + esc(p.identity) + '"/>'
          : '<div class="rf-pick-av">' + RF_ICONS.userSm + '</div>';
        var sub = (p.group ? p.group + ' · ' : '') + Number(p.vector_count || 0) + ' vector(s)';
        return '<button type="button" class="rf-pick-item' + (state.testEnrollSlug === p.slug ? ' selected' : '') + '" data-rf-pick="' + esc(p.slug) + '">' +
          av + '<div class="rf-pick-info"><div class="rf-pick-name" title="' + esc(p.identity) + '">' + esc(p.identity) + '</div><div class="rf-pick-meta">' + esc(sub) + '</div></div></button>';
      }).join('') : '<div style="font-size:.8rem;color:var(--ap-text-secondary);padding:8px">No enrolled people match "' + esc(state.testEnrollFilter) + '". Switch to "New Person" to enroll them.</div>') +
      '</div>' +
      '<div class="rf-actions" style="margin-top:12px">' +
      '<button type="button" class="rf-btn rf-btn-ok" id="rf-te-save-existing"' + (!selectedProfile ? ' disabled' : '') + '>' + RF_ICONS.check + '<span>' + (selectedProfile ? 'Save Image &amp; Vector to "' + esc(selectedProfile.identity) + '"' : 'Select a Person Above to Enroll') + '</span></button>' +
      '</div>';

    var newHtml =
      '<div class="rf-form-grid">' +
      '<div class="rf-field"><label>Full Name</label><input class="rf-input" id="rf-te-new-name" placeholder="e.g. Ahmad Faizal" value="' + esc(state.testEnrollNewName) + '"/></div>' +
      '<div class="rf-field"><label>Group Folder</label><select class="rf-select" id="rf-te-new-grp">' + grpOpts + '</select></div>' +
      '</div>' +
      '<div class="rf-actions" style="margin-top:12px">' +
      '<button type="button" class="rf-btn rf-btn-ok" id="rf-te-save-new">' + RF_ICONS.plus + '<span>Enroll New Person &amp; Save Vector</span></button>' +
      '</div>';

    container.innerHTML =
      '<div class="rf-enroll-box">' +
      '<h3 style="margin:0 0 4px;font-size:.94rem">Face Not Recognized — Assign Identity</h3>' +
      '<p style="margin:0 0 12px;font-size:.82rem;color:var(--ap-text-secondary)">Pick an existing enrolled person below or create a new person. Proceeding saves both the photo and its 512-D face vector into the vector database.</p>' +
      '<div class="rf-mode-tabs">' +
      '<button type="button" class="rf-mode-tab' + (state.testEnrollMode === 'existing' ? ' active' : '') + '" data-rf-te-mode="existing">Existing Person (' + state.profiles.length + ')</button>' +
      '<button type="button" class="rf-mode-tab' + (state.testEnrollMode === 'new' ? ' active' : '') + '" data-rf-te-mode="new">New Person</button>' +
      '</div>' +
      (state.testEnrollMode === 'existing' ? existingHtml : newHtml) +
      '</div>';

    container.querySelectorAll('[data-rf-te-mode]').forEach(function (btn) {
      btn.onclick = function () {
        state.testEnrollMode = btn.getAttribute('data-rf-te-mode');
        renderTestEnrollPrompt(container, body);
      };
    });

    if (state.testEnrollMode === 'existing') {
      var filterEl = document.getElementById('rf-te-filter');
      if (filterEl) {
        filterEl.oninput = function (e) {
          var pos = e.target.selectionStart;
          state.testEnrollFilter = e.target.value;
          renderTestEnrollPrompt(container, body);
          restoreFocus('rf-te-filter', pos);
        };
      }
      container.querySelectorAll('[data-rf-pick]').forEach(function (item) {
        item.onclick = function () {
          state.testEnrollSlug = item.getAttribute('data-rf-pick');
          renderTestEnrollPrompt(container, body);
        };
      });
      var saveEx = document.getElementById('rf-te-save-existing');
      if (saveEx) {
        saveEx.onclick = async function () {
          var target = state.profiles.find(function (p) { return p.slug === state.testEnrollSlug; });
          if (!target || !state.testFile) return;
          saveEx.disabled = true;
          saveEx.textContent = 'Saving photo & vector…';
          try {
            var fd = new FormData();
            fd.append('image', state.testFile, state.testFileName || ('enrolled.' + guessExtFromMime(state.testFile.type)));
            var r = await api('/admin/api/profiles/' + encodeURIComponent(target.slug) + '/images', { method: 'POST', body: fd });
            if (!r.ok) {
              toast((r.data && r.data.reason) || 'Could not enroll image', false);
              saveEx.disabled = false;
              renderTestEnrollPrompt(container, body);
              return;
            }
            var prof = r.data && r.data.profile;
            var vc = prof ? Number(prof.vector_count || 0) : Number(r.data.vector_count || 0);
            var pc = prof && prof.images ? prof.images.length : 0;
            state.testUnrecognized = false;
            state.testResultHtml =
              '<div class="rf-box" style="margin-top:0;border-color:rgba(16,185,129,0.4)">' +
              '<div style="color:var(--ap-ok-fg);font-weight:600;margin-bottom:6px;display:inline-flex;align-items:center;gap:6px">' + RF_ICONS.check + '<span>Enrolled into Vector Database</span></div>' +
              '<div>Saved image &amp; face vector for <strong>' + esc(target.identity) + '</strong> (' + vc + ' vector(s) · ' + pc + ' photo(s) now stored).</div>' +
              '<div class="rf-actions" style="margin-top:10px"><button type="button" class="rf-btn rf-btn-primary rf-btn-sm" id="rf-te-retest">' + RF_ICONS.refresh + '<span>Re-Test Recognition</span></button></div>' +
              '</div>';
            toast('Saved image & vector for ' + target.identity);
            await refreshAll(false);
            var b = document.getElementById('rf-main-body');
            if (b && state.tab === 'test') renderTestFace(b);
          } catch (err) {
            toast('Error: ' + err.message, false);
            saveEx.disabled = false;
          }
        };
      }
    } else {
      var nameIn = document.getElementById('rf-te-new-name');
      var grpIn = document.getElementById('rf-te-new-grp');
      if (nameIn) nameIn.oninput = function (e) { state.testEnrollNewName = e.target.value; };
      if (grpIn) grpIn.onchange = function (e) { state.testEnrollNewGroup = e.target.value; };
      var saveNew = document.getElementById('rf-te-save-new');
      if (saveNew) {
        saveNew.onclick = async function () {
          var newName = (state.testEnrollNewName || '').trim();
          if (!newName) { toast('Enter a name for the new person', false); return; }
          if (!state.testFile) return;
          saveNew.disabled = true;
          saveNew.textContent = 'Enrolling person & vector…';
          try {
            var fd = new FormData();
            fd.append('identity', newName);
            fd.append('group_slug', state.testEnrollNewGroup || '');
            fd.append('image', state.testFile, state.testFileName || ('enrolled.' + guessExtFromMime(state.testFile.type)));
            var r = await api('/admin/api/profiles', { method: 'POST', body: fd });
            if (!r.ok) {
              toast((r.data && r.data.reason) || 'Enrollment failed', false);
              saveNew.disabled = false;
              renderTestEnrollPrompt(container, body);
              return;
            }
            state.testUnrecognized = false;
            state.testEnrollNewName = '';
            state.testResultHtml =
              '<div class="rf-box" style="margin-top:0;border-color:rgba(16,185,129,0.4)">' +
              '<div style="color:var(--ap-ok-fg);font-weight:600;margin-bottom:6px;display:inline-flex;align-items:center;gap:6px">' + RF_ICONS.check + '<span>New Person Enrolled into Vector Database</span></div>' +
              '<div>Saved image &amp; face vector for <strong>' + esc(newName) + '</strong>.</div>' +
              '<div class="rf-actions" style="margin-top:10px"><button type="button" class="rf-btn rf-btn-primary rf-btn-sm" id="rf-te-retest">' + RF_ICONS.refresh + '<span>Re-Test Recognition</span></button></div>' +
              '</div>';
            toast('Enrolled ' + newName);
            await refreshAll(false);
            var b = document.getElementById('rf-main-body');
            if (b && state.tab === 'test') renderTestFace(b);
          } catch (err) {
            toast('Error: ' + err.message, false);
            saveNew.disabled = false;
          }
        };
      }
    }
  }

  function renderTestFace(body) {
    var guestMode = isGuest();
    var sizeKb = state.testFile && state.testFile.size ? ' (' + Math.max(1, Math.round(state.testFile.size / 1024)) + ' KB)' : '';
    body.innerHTML =
      '<div class="rf-section-head"><div><h2>Test Face Recognition</h2><p>' +
      (guestMode
        ? 'Upload, drag &amp; drop, or paste an image (Ctrl+V) to test face matching and confidence scores against enrolled identities (read-only).'
        : 'Upload, drag &amp; drop, or paste an image (Ctrl+V) to test face matching and confidence scores. Unrecognized faces can be enrolled directly.') +
      '</p></div></div>' +
      '<div class="rf-upload-dropzone" id="rf-tf-drop">' +
      '<input id="rf-tf-file" type="file" accept=".jpg,.jpeg,.png,.webp,.bmp" style="display:none"/>' +
      (state.testPreview
        ? '<img src="' + esc(state.testPreview) + '" id="rf-tf-img" style="max-height:300px;max-width:100%;border-radius:8px;border:1px solid var(--ap-border);display:block;cursor:pointer" alt="Test photo preview"/>' +
          '<span style="margin-top:6px">' + esc(state.testFileName) + esc(sizeKb) + ' · Click preview to enlarge or drop a new image</span>'
        : RF_ICONS.uploadLg +
          '<strong>Drop an image here, paste with Ctrl+V, or browse</strong>' +
          '<span data-ac-face-model-sub="1">Supports JPG, PNG, WEBP, BMP · YuNet detection + CLIP ViT-B/32 · 768-D (patch32_v1.onnx) cosine match</span>') +
      '</div>' +
      '<div class="rf-action-bar">' +
      '<div class="rf-action-bar-group">' +
      '<label class="rf-btn" style="cursor:pointer" for="rf-tf-file">' + RF_ICONS.upload + '<span>Browse File</span></label>' +
      '<button type="button" class="rf-btn" id="rf-tf-paste">' + RF_ICONS.clipboard + '<span>Paste Clipboard</span></button>' +
      '<label class="rf-conf-control"><span>Min Confidence</span><input class="rf-input rf-conf-input" id="rf-tf-thr" type="number" min="50" max="99" step="1" value="' + esc(state.testThresholdPct || '88') + '" title="Minimum confidence (%)"/><span>%</span></label>' +
      '</div>' +
      '<div class="rf-action-bar-group">' +
      (state.testFile ? '<button type="button" class="rf-btn rf-btn-danger" id="rf-tf-clear">' + TRASH_SVG + '<span>Clear</span></button>' : '') +
      '<button type="button" class="rf-btn rf-btn-primary" id="rf-tf-run">' + RF_ICONS.scan + '<span>Test Recognition</span></button>' +
      '</div>' +
      '</div>' +
      '<div id="rf-tf-out" style="margin-top:16px">' + state.testResultHtml + '</div>' +
      '<div id="rf-tf-enroll"></div>';

    var enrollContainer = document.getElementById('rf-tf-enroll');
    function updateEnrollHint() {
      if (guestMode) {
        enrollContainer.innerHTML = state.testUnrecognized
          ? '<div class="rf-guest-readonly-note">' + RF_ICONS.lock + '<span>Unrecognized face detected. Enrolling new identities into the biometric database requires Administrator access.</span></div>'
          : '';
      } else {
        renderTestEnrollPrompt(enrollContainer, body);
      }
    }
    updateEnrollHint();

    var fileInput = document.getElementById('rf-tf-file');
    fileInput.onchange = function (e) {
      if (e.target.files && e.target.files[0]) {
        setTestFaceFile(e.target.files[0]);
      }
    };
    var thrInput = document.getElementById('rf-tf-thr');
    thrInput.oninput = function (e) { state.testThresholdPct = e.target.value; };

    var clrBtn = document.getElementById('rf-tf-clear');
    if (clrBtn) clrBtn.onclick = clearTestFaceFile;

    var prevImg = document.getElementById('rf-tf-img');
    if (prevImg) prevImg.onclick = function (e) { e.stopPropagation(); openViewer(state.testPreview, { title: 'Test Face Recognition Photo', filename: (state.testFile && state.testFile.name) || '' }); };

    var drop = document.getElementById('rf-tf-drop');
    drop.onclick = function () { if (!state.testPreview) fileInput.click(); };
    drop.ondragover = function (e) { e.preventDefault(); drop.classList.add('dragover'); };
    drop.ondragleave = function () { drop.classList.remove('dragover'); };
    drop.ondrop = function (e) {
      e.preventDefault();
      drop.classList.remove('dragover');
      var f = e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0];
      if (f && (!f.type || f.type.indexOf('image/') === 0)) {
        setTestFaceFile(f);
        toast('Image loaded');
      } else {
        toast('Drop a valid JPG, PNG, WEBP, or BMP image', false);
      }
    };

    document.getElementById('rf-tf-paste').onclick = async function () {
      if (!navigator.clipboard || typeof navigator.clipboard.read !== 'function') {
        toast('Press Ctrl+V to paste a copied image from your clipboard', true);
        return;
      }
      try {
        var items = await navigator.clipboard.read();
        for (var i = 0; i < items.length; i++) {
          var imgType = items[i].types.find(function (t) { return t.indexOf('image/') === 0; });
          if (imgType) {
            var blob = await items[i].getType(imgType);
            setTestFaceFile(blob, 'clipboard-image');
            toast('Image pasted from clipboard');
            return;
          }
        }
        toast('No image found in clipboard. Copy an image first or press Ctrl+V.', false);
      } catch (err) {
        toast('Clipboard permission needed — press Ctrl+V directly to paste your image', true);
      }
    };

    async function runRecognition() {
      var f = state.testFile || (fileInput.files && fileInput.files[0]);
      if (!f) { toast('Choose or paste a photo first', false); return; }
      var pct = Math.min(99, Math.max(50, Number(thrInput.value || state.testThresholdPct || 88)));
      var thrDecimal = (pct / 100).toFixed(2);
      var fd = new FormData();
      fd.append('image', f, state.testFileName || f.name || ('pasted.' + guessExtFromMime(f.type)));
      fd.append('threshold', thrDecimal);
      var runBtn = document.getElementById('rf-tf-run');
      runBtn.disabled = true;
      state.testUnrecognized = false;
      updateEnrollHint();
      document.getElementById('rf-tf-out').innerHTML = '<div style="color:var(--ap-text-secondary);font-size:.84rem">Running face detection and vector matching…</div>';
      try {
        var endpoint = guestMode ? '/guest/api/test-recognition' : '/admin/api/test-recognition';
        var r = await api(endpoint, { method: 'POST', body: fd });
        if (!r.ok) {
          toast((r.data && r.data.reason) || 'Test failed', false);
          document.getElementById('rf-tf-out').innerHTML = '<div class="rf-err-banner">' + esc((r.data && r.data.reason) || 'Recognition test failed.') + '</div>';
          return;
        }
        var dets = r.data.matches || r.data.detections || [];
        var hasUnknownFace = dets.some(function (x) {
          return (!x.identity || x.identity === 'Unknown') && !x.reason;
        }) || (dets.length > 0 && dets.every(function (x) { return !x.identity || x.identity === 'Unknown'; }));

        state.testUnrecognized = hasUnknownFace;
        state.testResultHtml = dets.length ? '<div class="rf-grid">' + dets.map(function (x, i) {
          var ok = x.identity && x.identity !== 'Unknown';
          var confPct = (Number(x.confidence || 0) * 100).toFixed(1) + '%';
          return '<div class="rf-card rf-card-col"><h3>Face ' + (i + 1) + ' <span class="rf-badge ' + (ok ? 'rf-badge-ok' : 'rf-badge-warn') + '">' + (ok ? 'MATCHED' : 'UNKNOWN') + '</span></h3>' +
            '<div><b>Identity:</b> ' + esc(x.identity || 'Unknown') + '</div>' +
            '<div><b>Confidence:</b> ' + confPct + '</div></div>';
        }).join('') + '</div>' : '<div class="rf-empty">No face detected in this image.</div>';
        document.getElementById('rf-tf-out').innerHTML = state.testResultHtml;
        updateEnrollHint();
      } catch (err) {
        toast('Error: ' + err.message, false);
        document.getElementById('rf-tf-out').innerHTML = '<div class="rf-err-banner">' + esc(err.message) + '</div>';
      } finally {
        runBtn.disabled = false;
      }
    }

    document.getElementById('rf-tf-run').onclick = runRecognition;
    var retestBtn = document.getElementById('rf-te-retest');
    if (retestBtn) retestBtn.onclick = runRecognition;
  }

  // ─── Mount Button Directly Under MCP Settings in LibreChat Rail ───────────
  function createAdminButton() {
    var btn = document.createElement('button');
    btn.type = 'button';
    btn.id = BTN_ID;
    btn.setAttribute('data-testid', 'nav-panel-arkib-admin');
    btn.setAttribute('aria-label', 'Admin Portal');
    btn.setAttribute('aria-pressed', state.open ? 'true' : 'false');
    btn.className = 'rf-admin-rail-btn flex h-9 w-9 items-center justify-center rounded-lg transition-colors' + (state.open ? ' rf-active' : '');
    btn.innerHTML =
      '<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="h-5 w-5" aria-hidden="true">' +
      '<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10"/>' +
      '<path d="m9 12 2 2 4-4"/>' +
      '</svg>' +
      '<span class="rf-rail-tooltip">Admin Portal</span>';
    btn.addEventListener('mouseenter', function () {
      var tip = btn.querySelector('.rf-rail-tooltip');
      if (!tip) return;
      var rect = btn.getBoundingClientRect();
      tip.style.top = Math.round(rect.top + rect.height / 2 - (tip.offsetHeight || 28) / 2) + 'px';
      tip.style.left = Math.round(rect.right + 12) + 'px';
    });
    btn.addEventListener('click', function (ev) {
      ev.preventDefault();
      ev.stopPropagation();
      if (state.open && !isGuest()) closeAdmin();
      else openAdmin();
    });
    return btn;
  }

  function createGuestButton() {
    var btn = document.createElement('button');
    btn.type = 'button';
    btn.id = GUEST_BTN_ID;
    btn.setAttribute('data-testid', 'nav-panel-arkib-guest');
    btn.setAttribute('aria-label', 'Guest Portal (Read-Only)');
    btn.setAttribute('aria-pressed', state.open && isGuest() ? 'true' : 'false');
    btn.className = 'rf-admin-rail-btn rf-guest-rail-btn flex h-9 w-9 items-center justify-center rounded-lg transition-colors' + (state.open && isGuest() ? ' rf-active' : '');
    btn.innerHTML =
      '<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="h-5 w-5" aria-hidden="true">' +
      '<path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0"/>' +
      '<circle cx="12" cy="12" r="3"/>' +
      '</svg>' +
      '<span class="rf-rail-tooltip">Guest Portal (Read-Only)</span>';
    btn.addEventListener('mouseenter', function () {
      var tip = btn.querySelector('.rf-rail-tooltip');
      if (!tip) return;
      var rect = btn.getBoundingClientRect();
      tip.style.top = Math.round(rect.top + rect.height / 2 - (tip.offsetHeight || 28) / 2) + 'px';
      tip.style.left = Math.round(rect.right + 12) + 'px';
    });
    btn.addEventListener('click', function (ev) {
      ev.preventDefault();
      ev.stopPropagation();
      if (state.open && isGuest()) closeAdmin();
      else openGuest();
    });
    return btn;
  }

  function mountAdminButton() {
    var mcpBtn = document.querySelector('[data-testid="nav-panel-mcp-builder"]');
    if (!mcpBtn || !mcpBtn.parentElement) return;
    state.railEl = mcpBtn.closest('.bg-surface-sidebar') || mcpBtn.parentElement.parentElement;
    var adminBtn = document.getElementById(BTN_ID);
    if (!adminBtn) {
      adminBtn = createAdminButton();
      mcpBtn.insertAdjacentElement('afterend', adminBtn);
    } else if (adminBtn.previousElementSibling !== mcpBtn) {
      mcpBtn.insertAdjacentElement('afterend', adminBtn);
    }
    var oldGuestBtn = document.getElementById(GUEST_BTN_ID);
    if (oldGuestBtn) oldGuestBtn.remove();
    if (state.open) positionStage();
  }

  document.addEventListener('click', function (ev) {
    if (!ev.target.closest || (!ev.target.closest('.rf-menu-pop') && !ev.target.closest('.rf-folder-act') && !ev.target.closest('.rf-card-menu-btn'))) {
      closeMenus();
    }
    if (!state.open) return;
    var target = ev.target && ev.target.closest ? ev.target.closest('button, a') : null;
    if (!target || target.id === BTN_ID || target.id === GUEST_BTN_ID) return;
    var tid = target.getAttribute('data-testid') || '';
    if (tid.indexOf('nav-panel-') === 0 || tid === 'new-chat-button' || tid === 'open-sidebar-button') {
      closeAdmin();
    }
  }, true);

  document.addEventListener('keydown', function (ev) {
    if (ev.key === 'Escape') {
      if (document.querySelector('.rf-menu-pop')) { closeMenus(); return; }
      var modals = document.querySelectorAll('.rf-modal-backdrop');
      if (modals.length) { modals[modals.length - 1].remove(); return; }
      if (state.open) closeAdmin();
    }
  });

  document.addEventListener('paste', function (ev) {
    if (!state.open || (!state.authed && !isGuest()) || state.tab !== 'test') return;
    if (document.querySelector('.rf-modal-backdrop')) return;
    var cd = ev.clipboardData || window.clipboardData;
    if (!cd || !cd.items) return;
    for (var i = 0; i < cd.items.length; i++) {
      var item = cd.items[i];
      if (item && item.type && item.type.indexOf('image/') === 0) {
        var f = item.getAsFile();
        if (f) {
          ev.preventDefault();
          setTestFaceFile(f, 'clipboard-image');
          toast('Image pasted from clipboard');
          return;
        }
      }
    }
  });

  window.addEventListener('resize', function () { if (state.open) positionStage(); });

  var domObserver = new MutationObserver(mountAdminButton);
  domObserver.observe(document.documentElement, { childList: true, subtree: true });

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mountAdminButton);
  else mountAdminButton();

  function handlePortalHash() {
    var h = window.location.hash || '';
    if (h === '#arkib-admin' || h === '#rojakface-admin') {
      setTimeout(openAdmin, 450);
    }
  }
  handlePortalHash();
  window.addEventListener('hashchange', handlePortalHash);
})();


// ═════════════════════════════════════════════════════════════════════════════
// Arkib Canvas — Split-Screen Right-Side Drawer (Zero-LLM-Token Native UI)
// Mode 1: Jawi & Manuscript OCR Workbench (`ocr`)
// Mode 2: Identity & Photo Enrollment Canvas (`enroll`)
// Mode 3: Before & After Comparison Studio (`compare`)
// ═════════════════════════════════════════════════════════════════════════════
(function () {
  var API_ORIGIN = (window.location.hostname === '127.0.0.1' || window.location.hostname === 'localhost')
    ? ('http://' + window.location.hostname + ':8005')
    : 'http://127.0.0.1:8005';
  var API_BASE = (window.__arkibShared && window.__arkibShared.API_BASE) || API_ORIGIN;
  var DRAWER_ID = 'ac-drawer';
  var RAIL_BTN_ID = 'ac-canvas-rail-btn';

  // Crisp inline monochrome SVGs (14px-16px, stroke="currentColor", stroke-width="1.75")
  function acSvg(d, size) {
    var s = size || 14;
    return '<svg xmlns="http://www.w3.org/2000/svg" width="' + s + '" height="' + s + '" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' + d + '</svg>';
  }
  var AC_ICONS = {
    layers: acSvg('<polygon points="12 2 2 7 12 12 22 7 12 2"/><polyline points="2 17 12 22 22 17"/><polyline points="2 12 12 17 22 12"/>', 16),
    book: acSvg('<path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H20v20H6.5a2.5 2.5 0 0 1 0-5H20"/>', 14),
    user: acSvg('<path d="M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2"/><circle cx="12" cy="7" r="4"/>', 14),
    users: acSvg('<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/>', 14),
    columns: acSvg('<rect x="3" y="4" width="18" height="16" rx="2"/><line x1="12" y1="4" x2="12" y2="20"/>', 14),
    pen: acSvg('<path d="M12 20h9"/><path d="M16.5 3.5a2.12 2.12 0 0 1 3 3L7 19l-4 1 1-4Z"/>', 14),
    languages: acSvg('<path d="m5 8 6 6"/><path d="m4 14 6-6 2-3"/><path d="M2 5h12"/><path d="M7 2h1"/><path d="m22 22-5-10-5 10"/><path d="M14 18h6"/>', 14),
    image: acSvg('<rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="8.5" cy="8.5" r="1.5"/><path d="m21 15-5-5L5 21"/>', 14),
    imageLg: acSvg('<rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="8.5" cy="8.5" r="1.5"/><path d="m21 15-5-5L5 21"/>', 22),
    crop: acSvg('<path d="M6 2v14a2 2 0 0 0 2 2h14"/><path d="M18 22V8a2 2 0 0 0-2-2H2"/>', 14),
    upload: acSvg('<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" y1="3" x2="12" y2="15"/>', 14),
    uploadLg: acSvg('<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" y1="3" x2="12" y2="15"/>', 18),
    rotL: acSvg('<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/>', 13),
    rotR: acSvg('<path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/>', 13),
    globe: acSvg('<circle cx="12" cy="12" r="10"/><line x1="2" y1="12" x2="22" y2="12"/><path d="M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z"/>', 14),
    lock: acSvg('<rect x="3" y="11" width="18" height="11" rx="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>', 14),
    fileText: acSvg('<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="16" y1="13" x2="8" y2="13"/><line x1="16" y1="17" x2="8" y2="17"/>', 14),
    archive: acSvg('<rect width="20" height="5" x="2" y="3" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/>', 14),
    shield: acSvg('<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/>', 14),
    clipboard: acSvg('<rect width="8" height="4" x="8" y="2" rx="1"/><path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2"/>', 14),
    packageBox: acSvg('<path d="M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z"/><path d="m3.3 7 8.7 5 8.7-5"/><path d="M12 22V12"/>', 14),
    calendar: acSvg('<rect width="18" height="18" x="3" y="4" rx="2"/><line x1="16" y1="2" x2="16" y2="6"/><line x1="8" y1="2" x2="8" y2="6"/><line x1="3" y1="10" x2="21" y2="10"/>', 14),
    chevronDown: '<svg class="ac-disclosure-chev" xmlns="http://www.w3.org/2000/svg" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>',
    close: acSvg('<line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/>', 15),
    arrowUpRight: acSvg('<line x1="7" y1="17" x2="17" y2="7"/><polyline points="7 7 17 7 17 17"/>', 12),
    check: acSvg('<polyline points="20 6 9 17 4 12"/>', 14),
    splitHandle: acSvg('<polyline points="8 7 3 12 8 17"/><polyline points="16 7 21 12 16 17"/>', 13)
  };

  var ac = {
    open: false,
    mode: 'ocr',
    lockedMode: false,
    sessionId: 'new',
    lastPathname: window.location.pathname,
    widthVw: 46,
    isAdmin: false,
    data: null,
    // Mode 1 (OCR) state
    ocrZoom: 1,
    ocrPanX: 0,
    ocrPanY: 0,
    activeStripIdx: -1,
    jawiText: '',
    rumiText: '',
    rumiManualOverride: false,
    lexiconPairs: [],
    previewTimer: null,
    // Mode 2 (Enroll) state
    enrollImg: null,
    enrollImgSrc: '',
    rotateDeg: 0,
    brightness: 100,
    contrast: 100,
    cropRect: null, // { x, y, w, h } in canvas CSS coordinates
    croppedDataUrl: '',
    enrollMode: 'new', // 'new' | 'existing'
    dragMode: null,
    dragStart: null,
    cropStart: null,
    // Mode 3 (Compare) state
    cmpBeforeFile: null,
    cmpAfterFile: null,
    // Dynamic face embedding model label fetched from /health
    faceModelLabel: 'CLIP ViT-B/32 · 768-D (patch32_v1.onnx)'
  };

  var acHealthFetched = false;
  function refreshFaceModelLabelFromHealth() {
    if (acHealthFetched) return;
    acHealthFetched = true;
    fetch(API_ORIGIN + '/health', { cache: 'no-store' })
      .then(function (r) { return r.ok ? r.json() : null; })
      .then(function (h) {
        if (!h || !h.face_embedding_model) return;
        var m = String(h.face_embedding_model);
        var dim = Number(h.face_embedding_dim || 0);
        var lbl = m.indexOf('clip_vit_b32') !== -1
          ? ('CLIP ViT-B/32 · ' + (dim || 768) + '-D (patch32_v1.onnx)')
          : m.indexOf('mobilefacenet') !== -1
            ? ('MobileFaceNet · ' + (dim || 512) + '-D (w600k_mbf.onnx)')
            : (m + (dim ? (' · ' + dim + '-D') : ''));
        ac.faceModelLabel = lbl;
        document.querySelectorAll('[data-ac-face-model-sub="1"]').forEach(function (el) {
          if (el.textContent.indexOf('Supports JPG') !== -1) {
            el.textContent = 'Supports JPG, PNG, WEBP, BMP · YuNet detection + ' + lbl + ' cosine match';
          } else {
            el.textContent = 'JPEG, PNG, WEBP · YuNet 5-point aligned for ' + lbl;
          }
        });
      })
      .catch(function () {});
  }

  function esc(s) {
    return String(s == null ? '' : s)
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;');
  }

  function apiUrl(path) {
    if (!path) return '';
    if (path.indexOf('http://') === 0 || path.indexOf('https://') === 0 || path.indexOf('data:') === 0) return path;
    return API_ORIGIN + path;
  }

  async function acApi(path, opts) {
    var o = Object.assign({ credentials: 'include' }, opts || {});
    var resp = await fetch(API_ORIGIN + path, o);
    var data = {};
    try { data = await resp.json(); } catch (_) { data = {}; }
    return { ok: resp.ok, status: resp.status, data: data };
  }

  function acToast(msg, ok) {
    var el = document.createElement('div');
    el.className = 'rf-toast' + (ok === false ? ' rf-toast-err' : '');
    el.textContent = msg;
    document.body.appendChild(el);
    setTimeout(function () { el.remove(); }, 3800);
  }

  function parseCanvasHash(raw) {
    if (!raw) return null;
    var idx = raw.indexOf('#arkib-canvas:');
    if (idx === -1) return null;
    var frag = raw.slice(idx + '#arkib-canvas:'.length);
    var parts = frag.split(':');
    var mode = (parts[0] === 'enroll') ? 'enroll' : (parts[0] === 'compare') ? 'compare' : 'ocr';
    var id = (parts[1] || 'latest').replace(/[^a-zA-Z0-9_-]/g, '') || 'latest';
    return { mode: mode, id: id };
  }

  function applyDrawerWidth(pxOrVw) {
    var val = typeof pxOrVw === 'number' ? (pxOrVw + 'vw') : String(pxOrVw);
    document.documentElement.style.setProperty('--ac-width', val);
  }

  function ensureDrawer() {
    var el = document.getElementById(DRAWER_ID);
    if (el) return el;
    el = document.createElement('aside');
    el.id = DRAWER_ID;
    el.className = 'arkib-canvas';
    el.setAttribute('aria-label', 'Arkib Canvas');
    el.innerHTML =
      '<div class="ac-resize-handle" id="ac-resize-handle" title="Drag to resize Canvas"></div>' +
      '<header class="ac-header">' +
      '  <div class="ac-title-wrap">' +
      '    <span class="ac-header-title" id="ac-header-title">' + AC_ICONS.layers + '<span>Arkib Canvas</span></span>' +
      '    <span class="ac-role-pill" id="ac-role-pill"><span class="ac-role-dot"></span><span id="ac-role-label">Guest · Staged Approval</span></span>' +
      '  </div>' +
      '  <div class="ac-header-actions">' +
      '    <button type="button" class="ac-ghost-btn" id="ac-clear-btn" title="Clear workspace">Clear</button>' +
      '    <button type="button" class="ac-ghost-btn ac-icon-only" id="ac-close-btn" aria-label="Close Arkib Canvas" title="Close">' + AC_ICONS.close + '</button>' +
      '  </div>' +
      '</header>' +
      '<nav class="ac-mode-tabs" id="ac-mode-tabs" role="tablist" aria-label="Arkib Canvas Modes">' +
      '  <button type="button" class="ac-mode-tab" role="tab" aria-selected="false" data-ac-mode="ocr">' + AC_ICONS.book + '<span>Jawi OCR</span></button>' +
      '  <button type="button" class="ac-mode-tab" role="tab" aria-selected="false" data-ac-mode="enroll">' + AC_ICONS.user + '<span>Enrollment</span></button>' +
      '  <button type="button" class="ac-mode-tab" role="tab" aria-selected="false" data-ac-mode="compare">' + AC_ICONS.columns + '<span>Before / After</span></button>' +
      '</nav>' +
      '<div class="ac-body" id="ac-body"><div class="ac-empty-state">Loading…</div></div>' +
      '<footer class="ac-footer" id="ac-footer"></footer>';
    document.body.appendChild(el);

    document.getElementById('ac-close-btn').onclick = closeCanvas;
    document.getElementById('ac-clear-btn').onclick = function () {
      ac.cmpBeforeFile = null;
      ac.cmpAfterFile = null;
      loadSession(ac.mode, 'new');
    };
    el.querySelectorAll('[data-ac-mode]').forEach(function (btn) {
      btn.onclick = function () {
        var nextMode = btn.getAttribute('data-ac-mode');
        if (nextMode !== ac.mode) {
          openCanvas(nextMode, 'new', false);
        }
      };
    });

    // Draggable left-edge hairline resize handle (360px .. 75vw)
    var handle = document.getElementById('ac-resize-handle');
    handle.addEventListener('mousedown', function (ev) {
      ev.preventDefault();
      document.body.classList.add('ac-canvas-resizing');
      var onMove = function (e) {
        var vw = ((window.innerWidth - e.clientX) / window.innerWidth) * 100;
        var minVw = (360 / window.innerWidth) * 100;
        ac.widthVw = Math.max(minVw, Math.min(75, vw));
        applyDrawerWidth(ac.widthVw.toFixed(2) + 'vw');
      };
      var onUp = function () {
        document.body.classList.remove('ac-canvas-resizing');
        window.removeEventListener('mousemove', onMove);
        window.removeEventListener('mouseup', onUp);
      };
      window.addEventListener('mousemove', onMove);
      window.addEventListener('mouseup', onUp);
    });

    return el;
  }

  function updateRailButtonState() {
    var b = document.getElementById(RAIL_BTN_ID);
    if (!b) return;
    b.classList.toggle('ac-active', ac.open);
    b.setAttribute('aria-pressed', ac.open ? 'true' : 'false');
  }

  function resetCanvasState() {
    ac.sessionId = 'new';
    ac.data = null;
    ac.jawiText = '';
    ac.rumiText = '';
    ac.rumiManualOverride = false;
    ac.lexiconPairs = [];
    ac.enrollImg = null;
    ac.enrollImgSrc = '';
    ac.cropRect = null;
    ac.croppedDataUrl = '';
    ac.rotateDeg = 0;
    ac.brightness = 100;
    ac.contrast = 100;
    ac.cmpBeforeFile = null;
    ac.cmpAfterFile = null;
  }

  function closeCanvas() {
    ac.open = false;
    ac.lockedMode = false;
    resetCanvasState();
    document.body.classList.remove('ac-canvas-open');
    var el = document.getElementById(DRAWER_ID);
    if (el) el.remove();
    updateRailButtonState();
    if (window.location.hash && window.location.hash.indexOf('#arkib-canvas:') === 0) {
      try { history.replaceState(null, '', window.location.pathname + window.location.search); } catch (_) {}
    }
  }

  async function openCanvas(mode, id, lockedMode) {
    var adminStage = document.getElementById('rf-admin-stage');
    if (adminStage && adminStage.style.display !== 'none') {
      return;
    }
    ac.mode = (mode === 'enroll') ? 'enroll' : (mode === 'compare') ? 'compare' : 'ocr';
    ac.sessionId = id || 'new';
    ac.lockedMode = !!lockedMode;
    ac.lastPathname = window.location.pathname;
    ac.open = true;
    applyDrawerWidth(ac.widthVw + 'vw');
    document.body.classList.add('ac-canvas-open');
    ensureDrawer();
    var tabsEl = document.getElementById('ac-mode-tabs');
    if (tabsEl) tabsEl.style.display = ac.lockedMode ? 'none' : 'flex';
    var titleEl = document.getElementById('ac-header-title');
    if (titleEl) {
      if (ac.lockedMode) {
        titleEl.innerHTML = ac.mode === 'ocr'
          ? (AC_ICONS.book + '<span>Jawi OCR Workbench</span>')
          : ac.mode === 'compare'
            ? (AC_ICONS.columns + '<span>Before / After Studio</span>')
            : (AC_ICONS.user + '<span>Identity Enrollment</span>');
      } else {
        titleEl.innerHTML = AC_ICONS.layers + '<span>Arkib Canvas</span>';
      }
    }
    updateRailButtonState();
    await loadSession(ac.mode, ac.sessionId);
  }

  async function loadSession(mode, id) {
    var el = ensureDrawer();
    el.querySelectorAll('[data-ac-mode]').forEach(function (b) {
      var active = b.getAttribute('data-ac-mode') === mode;
      b.classList.toggle('ac-active', active);
      b.setAttribute('aria-selected', active ? 'true' : 'false');
    });
    var body = document.getElementById('ac-body');
    var footer = document.getElementById('ac-footer');
    body.innerHTML = '<div class="ac-empty-state">Loading ' + (mode === 'ocr' ? 'Jawi OCR Workbench' : mode === 'compare' ? 'Before & After Studio' : 'Enrollment Canvas') + '…</div>';
    footer.innerHTML = '';

    try {
      var r = await acApi('/canvas/api/session/' + encodeURIComponent(mode) + '/' + encodeURIComponent(id || 'new'));
      if (!r.ok || !r.data) {
        body.innerHTML = '<div class="ac-section"><div class="rf-err-banner">Could not load Arkib Canvas session (' + esc(r.data && r.data.reason || r.status) + ').</div></div>';
        return;
      }
      ac.data = r.data;
      ac.isAdmin = !!r.data.is_admin;
      if (!ac.isAdmin) {
        try {
          var sChk = await acApi('/admin/api/session');
          if (sChk && sChk.ok && sChk.data && sChk.data.authenticated) {
            ac.isAdmin = true;
          }
        } catch (_) {}
      }
      ac.sessionId = r.data.session_id || id || 'new';
      var pill = document.getElementById('ac-role-pill');
      var pillLbl = document.getElementById('ac-role-label');
      if (pill) {
        pill.className = 'ac-role-pill' + (ac.isAdmin ? ' ac-admin' : '');
      }
      if (pillLbl) {
        pillLbl.textContent = ac.isAdmin ? 'Staff · Direct Commit' : 'Guest · Staged Approval';
      }
      // Role consistency: hide Enrollment tab for Guest sessions
      var enrollTab = document.querySelector('#ac-mode-tabs [data-ac-mode="enroll"]');
      if (enrollTab) enrollTab.style.display = ac.isAdmin ? '' : 'none';
      refreshFaceModelLabelFromHealth();
      if (mode === 'enroll' && !ac.isAdmin) {
        body.innerHTML =
          '<section class="ac-section">' +
          '  <div class="ac-section-head"><span class="ac-section-label">' + AC_ICONS.lock + '<span>Identity Enrollment (Staff Only)</span></span></div>' +
          '  <p class="ac-helper-copy">Identity enrollment and archive profile browsing are restricted to authorized Staff sessions.</p>' +
          '</section>';
        footer.innerHTML =
          '<span class="ac-footer-note">Guest session · enrollment restricted</span>';
        return;
      }
      if (mode === 'ocr') {
        ac.ocrZoom = 1;
        ac.ocrPanX = 0;
        ac.ocrPanY = 0;
        ac.activeStripIdx = -1;
        var rawJ = String(r.data.raw_jawi_text || '').replace(/[\u064B-\u065F\u0670\u06D6-\u06ED]/g, '');
        var corrJ = (Array.isArray(r.data.corrected_jawi_lines) && r.data.corrected_jawi_lines.length)
          ? r.data.corrected_jawi_lines.join('\n').replace(/[\u064B-\u065F\u0670\u06D6-\u06ED]/g, '')
          : rawJ;
        ac.initialJawiText = rawJ;
        ac.jawiText = corrJ;
        ac.rumiText = String(r.data.standard_malay_rumi_text || '');
        ac.initialRumiText = ac.rumiText;
        ac.initialCoveragePct = typeof r.data.coverage_pct === 'number' ? r.data.coverage_pct : null;
        ac.latestCoveragePct = ac.initialCoveragePct;
        ac.latestHijriDates = Array.isArray(r.data.hijri_colophon_dates) ? r.data.hijri_colophon_dates : [];
        ac.ocrDiffMode = 'side';
        ac.rumiManualOverride = false;
        ac.lexiconPairs = [];
        renderOcrWorkbench(body, footer);
      } else if (mode === 'compare') {
        ac.compareView = 'slider';
        ac.compareDiffMode = 'side';
        ac.compareSliderPct = 50;
        ac.compareMetaChangedOnly = false;
        ac.cmpBeforeFile = null;
        ac.cmpAfterFile = null;
        renderCompareCanvas(body, footer);
      } else {
        ac.rotateDeg = 0;
        ac.brightness = 100;
        ac.contrast = 100;
        ac.cropRect = null;
        ac.croppedDataUrl = '';
        ac.enrollImg = null;
        ac.enrollImgSrc = r.data.image_url ? apiUrl(r.data.image_url) : '';
        ac.enrollMode = 'new';
        renderEnrollCanvas(body, footer);
      }
    } catch (err) {
      body.innerHTML = '<div class="ac-section"><div class="rf-err-banner">Could not reach local ArkibVision server (port 8005): ' + esc(err.message) + '</div></div>';
    }
  }

  // Bind collapsible disclosure sections cleanly
  function bindDisclosures(root) {
    root.querySelectorAll('.ac-disclosure-trigger').forEach(function (trig) {
      trig.onclick = function () {
        var box = trig.closest('.ac-disclosure');
        if (!box) return;
        var open = box.classList.toggle('ac-open');
        trig.setAttribute('aria-expanded', open ? 'true' : 'false');
      };
    });
  }

  // ─── Mode 1: Jawi & Manuscript OCR Workbench ──────────────────────────────
  function renderOcrWorkbench(body, footer) {
    var d = ac.data || {};
    var chunks = Array.isArray(d.chunks) ? d.chunks : [];
    var docs = Array.isArray(d.documents) ? d.documents : [];
    var activeImgUrl = ac.activeStripIdx >= 0 && chunks[ac.activeStripIdx]
      ? chunks[ac.activeStripIdx].enhanced_chunk_url
      : (d.image_url ? apiUrl(d.image_url) : '');

    var stripHtml = chunks.length
      ? '<div class="ac-strip-list">' +
        '<button type="button" class="ac-strip-btn' + (ac.activeStripIdx === -1 ? ' ac-active' : '') + '" data-ac-strip="-1">Full Scan</button>' +
        chunks.map(function (c, i) {
          var badge = c.has_rubrication ? '<span class="ac-badge-red">Red Ink</span>' : '';
          return '<button type="button" class="ac-strip-btn' + (ac.activeStripIdx === i ? ' ac-active' : '') + '" data-ac-strip="' + i + '">' +
            esc(c.region_label || ('Strip ' + (i + 1))) + ' (' + esc(c.detected_text_lines || 1) + 'L) ' + badge + '</button>';
        }).join('') +
        '</div>'
      : '';

    var hasOcrText = !!(String(ac.jawiText || '').trim() || String(ac.rumiText || '').trim());
    var cov = (hasOcrText && typeof d.coverage_pct === 'number') ? d.coverage_pct.toFixed(1) + '%' : '—';
    var covCls = (hasOcrText && typeof d.coverage_pct === 'number') ? 'ac-badge-cov' : 'ac-badge-cov ac-badge-muted';
    var styleLbl = d.script_style === 'old_classical_jawi_or_mixed' ? 'Old Classical Jawi' : 'Modern Jawi';
    var hijri = Array.isArray(d.hijri_colophon_dates) ? d.hijri_colophon_dates : [];
    var hijriHtml = hijri.length
      ? '<div id="ac-hijri-bar" class="ac-hijri-bar">' + AC_ICONS.calendar + '<span>Colophon Date: ' +
        hijri.map(function (h) { return esc(h.hijri_date) + ' → ' + esc(h.gregorian_date_masihi); }).join(' · ') + '</span></div>'
      : '<div id="ac-hijri-bar" class="ac-hijri-bar" style="display:none"></div>';

    body.innerHTML =
      (activeImgUrl
        ? '<section class="ac-section">' +
          '  <div class="ac-section-head">' +
          '    <span class="ac-section-label">' + AC_ICONS.image + '<span>Scan Viewer' + (d.file ? ' · ' + esc(d.file) : '') + '</span>' + (d.has_rubrication ? ' <span class="ac-badge-red">Dakwat Merah</span>' : '') + '</span>' +
          '    <div class="ac-photo-controls">' +
          '      <button type="button" class="ac-btn ac-btn-secondary ac-btn-sm" id="ac-zoom-out" title="Zoom out">−</button>' +
          '      <button type="button" class="ac-btn ac-btn-secondary ac-btn-sm" id="ac-zoom-reset" title="Reset zoom">100%</button>' +
          '      <button type="button" class="ac-btn ac-btn-secondary ac-btn-sm" id="ac-zoom-in" title="Zoom in">+</button>' +
          '    </div>' +
          '  </div>' +
          '  <div class="ac-scan-viewport" id="ac-scan-vp"><img id="ac-scan-img" src="' + esc(activeImgUrl) + '" alt="Manuscript scan"/></div>' +
          stripHtml +
          '</section>'
        : '') +
      '<section class="ac-section">' +
      '  <div class="ac-section-head">' +
      '    <span class="ac-section-label">' + AC_ICONS.pen + '<span>Jawi Editor (RTL)</span></span>' +
      '    <div class="ac-jawi-keys" aria-label="Malay Jawi Helper Keys">' +
      ['چ', 'ڠ', 'ڤ', 'ݢ', 'ڽ', 'ۏ'].map(function (ch) {
        return '<button type="button" class="ac-jawi-key" data-ac-jawi="' + ch + '" title="Insert ' + ch + '">' + ch + '</button>';
      }).join('') +
      '    </div>' +
      '  </div>' +
      '  <div class="ac-field arkib-field">' +
      '    <textarea id="ac-jawi-ta" class="ac-textarea ac-jawi-textarea" dir="rtl" spellcheck="false" placeholder="توليس اتاو سونتيڠ تيکس جاوي دسيني...">' + esc(ac.jawiText) + '</textarea>' +
      '  </div>' +
      '</section>' +
      '<section class="ac-section">' +
      '  <div class="ac-section-head">' +
      '    <span class="ac-section-label">' + AC_ICONS.languages + '<span>Live Standard Bahasa Malaysia (Rumi)</span></span>' +
      '    <div class="ac-muted-meta">' +
      '      <span id="ac-style-lbl">' + esc(styleLbl) + '</span>' +
      '      <span class="' + covCls + '" id="ac-cov-badge">FST Coverage: ' + esc(cov) + '</span>' +
      '    </div>' +
      '  </div>' +
      hijriHtml +
      '  <div class="ac-field arkib-field">' +
      '    <textarea id="ac-rumi-ta" class="ac-textarea ac-rumi-textarea" placeholder="Deterministic Rumi transliteration appears here automatically (<5ms)…">' + esc(ac.rumiText) + '</textarea>' +
      '  </div>' +
      '</section>' +
      '<section class="ac-section" id="ac-ocr-diff-card">' +
      '  <div class="ac-diff-toolbar">' +
      '    <div class="ac-seg-group" role="group" aria-label="Diff View Mode">' +
      '      <button type="button" class="ac-seg-btn' + (ac.ocrDiffMode !== 'unified' ? ' active' : '') + '" data-ac-ocr-dm="side">Side-by-Side Diff</button>' +
      '      <button type="button" class="ac-seg-btn' + (ac.ocrDiffMode === 'unified' ? ' active' : '') + '" data-ac-ocr-dm="unified">Unified Diff</button>' +
      '    </div>' +
      '    <div class="ac-diff-pills" id="ac-ocr-diff-pills"></div>' +
      '  </div>' +
      '  <div id="ac-ocr-diff-view"></div>' +
      '</section>' +
      '<section class="ac-section">' +
      '  <div class="ac-section-head">' +
      '    <span class="ac-section-label">' + AC_ICONS.archive + '<span>Save to Archive (Optional)</span></span>' +
      '  </div>' +
      '  <p class="ac-helper-copy">Save your corrected Jawi &amp; Rumi text as an archival record under <strong>Admin Portal → Documents</strong>, or attach it to an existing document.</p>' +
      '  <div class="ac-form-grid">' +
      '    <div class="ac-field"><label for="ac-doc-slug">Save Under Document</label>' +
      '      <select id="ac-doc-slug" class="ac-select">' +
      '        <option value="">Save as New Archival Document</option>' +
      docs.map(function (doc) {
        var sel = (d.document_slug && d.document_slug === doc.slug) ? ' selected' : '';
        return '<option value="' + esc(doc.slug) + '"' + sel + '>' + esc(doc.title || doc.slug) + '</option>';
      }).join('') +
      '      </select>' +
      '    </div>' +
      '    <div class="ac-field"><label for="ac-ocr-title">Document Title</label><input id="ac-ocr-title" class="ac-input" placeholder="e.g. Surat Sultan 1324H" value="' + esc(d.file || '') + '"/></div>' +
      '  </div>' +
      '  <div class="ac-field"><label for="ac-ocr-notes">Notes</label><input id="ac-ocr-notes" class="ac-input" placeholder="Optional page number, folio, or condition notes…"/></div>' +
      '  <div class="ac-disclosure" id="ac-disc-lex">' +
      '    <button type="button" class="ac-disclosure-trigger" aria-expanded="false">' +
      '      <span class="ac-disclosure-left">' + AC_ICONS.book + '<span>Teach a New Jawi Word to Dictionary</span><span class="ac-disclosure-hint">Optional</span></span>' +
      AC_ICONS.chevronDown +
      '    </button>' +
      '    <div class="ac-disclosure-body">' +
      '      <p class="ac-helper-copy">If any Jawi word was misread, add its correct Malay (Rumi) spelling here so ArkibVision transliterates it accurately next time.</p>' +
      '      <div class="ac-form-grid">' +
      '        <div class="ac-field arkib-field"><label for="ac-lex-jawi">Jawi Word</label><input id="ac-lex-jawi" class="ac-input" dir="rtl" placeholder="ڤرلمباݢأن"/></div>' +
      '        <div class="ac-field arkib-field"><label for="ac-lex-rumi">DBP Rumi Word</label><input id="ac-lex-rumi" class="ac-input" placeholder="Perlembagaan"/></div>' +
      '      </div>' +
      '      <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;flex-wrap:wrap">' +
      '        <div id="ac-lex-list" class="ac-strip-list"></div>' +
      '        <button type="button" class="ac-btn ac-btn-secondary ac-btn-sm" id="ac-lex-add">+ Add Word</button>' +
      '      </div>' +
      '    </div>' +
      '  </div>' +
      '</section>';

    footer.innerHTML =
      '<div class="ac-footer-left">' +
      '  <button type="button" class="ac-ghost-btn" id="ac-dl-docx" title="Download Jawi + Rumi as Word (.docx)">' + AC_ICONS.fileText + '<span>DOCX</span></button>' +
      '  <button type="button" class="ac-ghost-btn" id="ac-dl-pdf" title="Download Rumi + Metadata as PDF (.pdf)">' + AC_ICONS.fileText + '<span>PDF</span></button>' +
      '</div>' +
      '<button type="button" class="ac-btn ac-btn-primary" id="ac-ocr-submit"' + (hasOcrText ? '' : ' disabled') + '>' +
      (ac.isAdmin ? 'Save Verified Transcription' : 'Submit Correction for Approval') +
      '</button>';

    bindDisclosures(body);

    // Scan zoom/pan bindings
    var img = document.getElementById('ac-scan-img');
    var vp = document.getElementById('ac-scan-vp');
    var updateImgTransform = function () {
      if (img) img.style.transform = 'translate(' + ac.ocrPanX + 'px,' + ac.ocrPanY + 'px) scale(' + ac.ocrZoom + ')';
      var zr = document.getElementById('ac-zoom-reset');
      if (zr) zr.textContent = Math.round(ac.ocrZoom * 100) + '%';
    };
    if (vp && img) {
      document.getElementById('ac-zoom-in').onclick = function () { ac.ocrZoom = Math.min(4, ac.ocrZoom + 0.35); updateImgTransform(); };
      document.getElementById('ac-zoom-out').onclick = function () { ac.ocrZoom = Math.max(0.6, ac.ocrZoom - 0.35); updateImgTransform(); };
      document.getElementById('ac-zoom-reset').onclick = function () { ac.ocrZoom = 1; ac.ocrPanX = 0; ac.ocrPanY = 0; updateImgTransform(); };
      vp.addEventListener('mousedown', function (ev) {
        var sx = ev.clientX - ac.ocrPanX;
        var sy = ev.clientY - ac.ocrPanY;
        var onM = function (e) { ac.ocrPanX = e.clientX - sx; ac.ocrPanY = e.clientY - sy; updateImgTransform(); };
        var onU = function () { window.removeEventListener('mousemove', onM); window.removeEventListener('mouseup', onU); };
        window.addEventListener('mousemove', onM);
        window.addEventListener('mouseup', onU);
      });
    }
    body.querySelectorAll('[data-ac-strip]').forEach(function (btn) {
      btn.onclick = function () {
        ac.activeStripIdx = parseInt(btn.getAttribute('data-ac-strip'), 10);
        ac.ocrZoom = 1; ac.ocrPanX = 0; ac.ocrPanY = 0;
        renderOcrWorkbench(body, footer);
      };
    });

    function computeWordDiffJs(beforeStr, afterStr) {
      var a = String(beforeStr || '').trim().split(/\s+/).filter(Boolean);
      var b = String(afterStr || '').trim().split(/\s+/).filter(Boolean);
      var n = a.length, m = b.length;
      if (n > 300 || m > 300) {
        var same = String(beforeStr || '').trim() === String(afterStr || '').trim();
        var bt = [{ text: String(beforeStr || '').trim(), kind: same ? 'eq' : 'del' }];
        var at = [{ text: String(afterStr || '').trim(), kind: same ? 'eq' : 'add' }];
        return { before: bt, after: at, unified: same ? bt : [bt[0], at[0]], changes: same ? 0 : 1 };
      }
      var dp = new Array(n + 1);
      for (var i = 0; i <= n; i++) dp[i] = new Uint16Array(m + 1);
      for (var ii = n - 1; ii >= 0; ii--) {
        for (var jj = m - 1; jj >= 0; jj--) {
          dp[ii][jj] = a[ii] === b[jj] ? dp[ii + 1][jj + 1] + 1 : Math.max(dp[ii + 1][jj], dp[ii][jj + 1]);
        }
      }
      var before = [], after = [], unified = [], changes = 0, x = 0, y = 0;
      while (x < n && y < m) {
        if (a[x] === b[y]) {
          var t = { text: a[x], kind: 'eq' };
          before.push(t); after.push(t); unified.push(t); x++; y++;
        } else if (dp[x + 1][y] >= dp[x][y + 1]) {
          var td = { text: a[x], kind: 'del' };
          before.push(td); unified.push(td); changes++; x++;
        } else {
          var ta = { text: b[y], kind: 'add' };
          after.push(ta); unified.push(ta); changes++; y++;
        }
      }
      while (x < n) { var td2 = { text: a[x++], kind: 'del' }; before.push(td2); unified.push(td2); changes++; }
      while (y < m) { var ta2 = { text: b[y++], kind: 'add' }; after.push(ta2); unified.push(ta2); changes++; }
      return { before: before, after: after, unified: unified, changes: changes };
    }

    function tokensToHtml(tokens) {
      if (!Array.isArray(tokens) || !tokens.length) return '<span style="opacity:.55">(empty)</span>';
      return tokens.map(function (t) {
        if (t.kind === 'del') return '<span class="ac-tok-del">' + esc(t.text) + '</span>';
        if (t.kind === 'add') return '<span class="ac-tok-add">' + esc(t.text) + '</span>';
        return esc(t.text);
      }).join(' ');
    }

    function syncOcrSubmitState() {
      var subBtn = document.getElementById('ac-ocr-submit');
      var hasTxt = !!(String(ac.jawiText || '').trim() || String(ac.rumiText || '').trim());
      if (subBtn) subBtn.disabled = !hasTxt;
      var covEl = document.getElementById('ac-cov-badge');
      if (covEl && !hasTxt) {
        covEl.textContent = 'FST Coverage: —';
        covEl.className = 'ac-badge-cov ac-badge-muted';
      }
    }

    function renderOcrLiveDiff() {
      var viewEl = document.getElementById('ac-ocr-diff-view');
      var pillsEl = document.getElementById('ac-ocr-diff-pills');
      if (!viewEl) return;
      var hasAnyTxt = !!(String(ac.jawiText || '').trim() || String(ac.rumiText || '').trim());
      var pillsHtml = '';
      if (!hasAnyTxt) {
        pillsHtml += '<span class="ac-st-pill ac-pill-muted">DBP Coverage: —</span>';
      } else if (typeof ac.initialCoveragePct === 'number' && typeof ac.latestCoveragePct === 'number') {
        pillsHtml += '<span class="ac-st-pill ac-pill-ok">DBP Coverage: ' + ac.initialCoveragePct.toFixed(1) + '% → ' + ac.latestCoveragePct.toFixed(1) + '%</span>';
      } else if (typeof ac.latestCoveragePct === 'number') {
        pillsHtml += '<span class="ac-st-pill ac-pill-ok">DBP Coverage: ' + ac.latestCoveragePct.toFixed(1) + '%</span>';
      }
      if (Array.isArray(ac.latestHijriDates) && ac.latestHijriDates.length) {
        var h0 = ac.latestHijriDates[0];
        pillsHtml += '<span class="ac-st-pill ac-pill-gold">' + esc(h0.hijri_date) + ' → ' + esc(h0.gregorian_date_masihi) + '</span>';
      }
      if (pillsEl) pillsEl.innerHTML = pillsHtml;

      var jDiff = computeWordDiffJs(ac.initialJawiText || '', ac.jawiText || '');
      var rDiff = computeWordDiffJs(ac.initialRumiText || '', ac.rumiText || '');
      if (ac.ocrDiffMode === 'unified') {
        viewEl.innerHTML =
          '<div class="ac-diff-pane" style="margin-bottom:10px">' +
          '<div class="ac-diff-pane-lbl">Unified Diff · Jawi (RTL)</div>' +
          '<div class="ac-diff-pane-body ac-diff-rtl">' + tokensToHtml(jDiff.unified) + '</div></div>' +
          '<div class="ac-diff-pane">' +
          '<div class="ac-diff-pane-lbl">Unified Diff · Standard Bahasa Malaysia (Rumi)</div>' +
          '<div class="ac-diff-pane-body">' + tokensToHtml(rDiff.unified) + '</div></div>';
      } else {
        viewEl.innerHTML =
          '<div class="ac-diff-pair" style="margin-bottom:10px">' +
          '<div class="ac-diff-pane"><div class="ac-diff-pane-lbl">Before · Raw OCR (Jawi RTL)</div><div class="ac-diff-pane-body ac-diff-rtl">' + tokensToHtml(jDiff.before) + '</div></div>' +
          '<div class="ac-diff-pane"><div class="ac-diff-pane-lbl">After · Corrected (Jawi RTL)</div><div class="ac-diff-pane-body ac-diff-rtl">' + tokensToHtml(jDiff.after) + '</div></div>' +
          '</div>' +
          '<div class="ac-diff-pair">' +
          '<div class="ac-diff-pane"><div class="ac-diff-pane-lbl">Before · Rumi Output (DBP)</div><div class="ac-diff-pane-body">' + tokensToHtml(rDiff.before) + '</div></div>' +
          '<div class="ac-diff-pane"><div class="ac-diff-pane-lbl">After · Verified Standard BM (Rumi)</div><div class="ac-diff-pane-body">' + tokensToHtml(rDiff.after) + '</div></div>' +
          '</div>';
      }
    }

    body.querySelectorAll('[data-ac-ocr-dm]').forEach(function (btn) {
      btn.onclick = function () {
        ac.ocrDiffMode = btn.getAttribute('data-ac-ocr-dm');
        body.querySelectorAll('[data-ac-ocr-dm]').forEach(function (b) {
          b.classList.toggle('active', b.getAttribute('data-ac-ocr-dm') === ac.ocrDiffMode);
        });
        renderOcrLiveDiff();
      };
    });
    renderOcrLiveDiff();

    // Jawi editor + 6-key helper bar + debounced 250ms deterministic preview
    var jawiTa = document.getElementById('ac-jawi-ta');
    var rumiTa = document.getElementById('ac-rumi-ta');
    var runPreview = async function () {
      var text = jawiTa.value;
      ac.jawiText = text;
      if (!text.trim()) {
        if (!ac.rumiManualOverride) { rumiTa.value = ''; ac.rumiText = ''; }
        renderOcrLiveDiff();
        return;
      }
      try {
        var r = await acApi('/canvas/api/jawi-preview', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ jawi_text: text })
        });
        if (r.ok && r.data) {
          if (!ac.rumiManualOverride) {
            ac.rumiText = r.data.standard_malay_rumi_text || '';
            rumiTa.value = ac.rumiText;
          }
          var covEl = document.getElementById('ac-cov-badge');
          if (typeof r.data.coverage_pct === 'number') {
            ac.latestCoveragePct = r.data.coverage_pct;
            if (ac.initialCoveragePct === null) ac.initialCoveragePct = r.data.coverage_pct;
            if (covEl) {
              covEl.textContent = 'FST Coverage: ' + r.data.coverage_pct.toFixed(1) + '%';
              covEl.className = 'ac-badge-cov';
            }
          }
          var stEl = document.getElementById('ac-style-lbl');
          if (stEl) stEl.textContent = r.data.script_style === 'old_classical_jawi_or_mixed' ? 'Old Classical Jawi' : 'Modern Jawi';
          var hb = document.getElementById('ac-hijri-bar');
          var hd = Array.isArray(r.data.hijri_colophon_dates) ? r.data.hijri_colophon_dates : [];
          ac.latestHijriDates = hd;
          if (hb) {
            if (hd.length) {
              hb.style.display = 'flex';
              hb.innerHTML = AC_ICONS.calendar + '<span>Colophon Date: ' + hd.map(function (h) { return esc(h.hijri_date) + ' → ' + esc(h.gregorian_date_masihi); }).join(' · ') + '</span>';
            } else {
              hb.style.display = 'none';
            }
          }
          renderOcrLiveDiff();
        }
      } catch (_) {}
    };
    var schedulePreview = function () {
      ac.jawiText = jawiTa.value;
      ac.rumiManualOverride = false;
      syncOcrSubmitState();
      renderOcrLiveDiff();
      clearTimeout(ac.previewTimer);
      ac.previewTimer = setTimeout(runPreview, 250);
    };
    jawiTa.addEventListener('input', schedulePreview);
    rumiTa.addEventListener('input', function () {
      ac.rumiText = rumiTa.value;
      syncOcrSubmitState();
      ac.rumiManualOverride = true;
      renderOcrLiveDiff();
    });

    body.querySelectorAll('[data-ac-jawi]').forEach(function (kbtn) {
      kbtn.onclick = function () {
        var ch = kbtn.getAttribute('data-ac-jawi');
        var start = jawiTa.selectionStart || 0;
        var end = jawiTa.selectionEnd || 0;
        var v = jawiTa.value;
        jawiTa.value = v.slice(0, start) + ch + v.slice(end);
        jawiTa.focus();
        jawiTa.selectionStart = jawiTa.selectionEnd = start + ch.length;
        schedulePreview();
      };
    });

    // Lexicon suggestion pairs
    var renderLexList = function () {
      var listEl = document.getElementById('ac-lex-list');
      if (!listEl) return;
      listEl.innerHTML = ac.lexiconPairs.map(function (p, i) {
        return '<span class="ac-strip-btn">' + esc(p.jawi) + ' → ' + esc(p.rumi) +
          ' <b style="cursor:pointer;color:var(--ac-crit-fg);margin-left:3px" data-ac-lex-rm="' + i + '">×</b></span>';
      }).join('');
      listEl.querySelectorAll('[data-ac-lex-rm]').forEach(function (rm) {
        rm.onclick = function () {
          ac.lexiconPairs.splice(parseInt(rm.getAttribute('data-ac-lex-rm'), 10), 1);
          renderLexList();
        };
      });
    };
    document.getElementById('ac-lex-add').onclick = function () {
      var jEl = document.getElementById('ac-lex-jawi');
      var rEl = document.getElementById('ac-lex-rumi');
      var j = jEl.value.trim();
      var r = rEl.value.trim();
      if (window.ArkibForm) {
        window.ArkibForm.clearFieldError(jEl);
        window.ArkibForm.clearFieldError(rEl);
      }
      if (!j || !r) {
        if (window.ArkibForm) {
          if (!j) window.ArkibForm.setFieldError(jEl, 'Enter a Jawi word.');
          if (!r) window.ArkibForm.setFieldError(rEl, 'Enter the DBP Rumi spelling.');
        } else {
          acToast('Enter both Jawi and DBP Rumi words.', false);
        }
        (!j ? jEl : rEl).focus();
        return;
      }
      ac.lexiconPairs.push({ jawi: j, rumi: r });
      jEl.value = '';
      rEl.value = '';
      renderLexList();
    };
    renderLexList();

    // Instant DOCX / PDF export straight from Jawi OCR Workbench
    var downloadExport = async function (fmt) {
      var jawiVal = jawiTa.value.trim();
      var rumiVal = rumiTa.value.trim();
      if (!jawiVal && !rumiVal) { acToast('Enter Jawi or Rumi text before downloading.', false); return; }
      var titleVal = (document.getElementById('ac-ocr-title') && document.getElementById('ac-ocr-title').value.trim()) || 'Jawi Archival Transcription';
      var notesVal = (document.getElementById('ac-ocr-notes') && document.getElementById('ac-ocr-notes').value.trim()) || '';
      try {
        var resp = await fetch(API_ORIGIN + '/canvas/api/export-transcription/' + fmt, {
          method: 'POST',
          credentials: 'include',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ title: titleVal, jawi_text: jawiVal, rumi_text: rumiVal, notes: notesVal })
        });
        if (!resp.ok) { acToast('Export failed (' + resp.status + ')', false); return; }
        var blob = await resp.blob();
        var url = URL.createObjectURL(blob);
        var a = document.createElement('a');
        a.href = url;
        a.download = titleVal.toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_|_$/g, '') + '.' + fmt;
        document.body.appendChild(a);
        a.click();
        a.remove();
        setTimeout(function () { URL.revokeObjectURL(url); }, 1500);
        acToast('Downloaded ' + fmt.toUpperCase() + ' file.', true);
      } catch (err) {
        acToast('Export error: ' + err.message, false);
      }
    };
    document.getElementById('ac-dl-docx').onclick = function () { downloadExport('docx'); };
    document.getElementById('ac-dl-pdf').onclick = function () { downloadExport('pdf'); };

    // Submit OCR Edit
    document.getElementById('ac-ocr-submit').onclick = async function () {
      var btn = this;
      var jawiVal = jawiTa.value.trim();
      var rumiVal = rumiTa.value.trim();
      if (window.ArkibForm) window.ArkibForm.clearFieldError(jawiTa);
      if (!jawiVal && !rumiVal) {
        if (window.ArkibForm) {
          window.ArkibForm.setFieldError(jawiTa, 'Enter Jawi or Rumi text before submitting.');
          jawiTa.focus();
        } else {
          acToast('Enter Jawi or Rumi text first.', false);
        }
        return;
      }
      btn.disabled = true;
      try {
        var r = await acApi('/canvas/api/submit-ocr-edit', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            session_id: ac.sessionId,
            document_slug: document.getElementById('ac-doc-slug').value || null,
            document_title: document.getElementById('ac-ocr-title').value.trim() || null,
            edited_jawi_text: jawiVal,
            edited_rumi_text: rumiVal,
            lexicon_suggestions: ac.lexiconPairs,
            notes: document.getElementById('ac-ocr-notes').value.trim() || null
          })
        });
        if (r.ok && r.data) {
          if (r.data.status === 'saved_by_admin') {
            acToast('Verified transcription saved (' + (r.data.document_slug || 'archive') + ', +' + (r.data.lexicon_added || 0) + ' lexicon pair(s)).', true);
          } else {
            acToast('Submitted for Admin approval: ' + (r.data.request_id || 'REQ'), true);
          }
        } else {
          acToast('Error: ' + (r.data && r.data.reason || 'Submit failed'), false);
        }
      } catch (err) {
        acToast('Error: ' + err.message, false);
      } finally {
        btn.disabled = false;
      }
    };
  }

  // ─── Mode 2: Identity & Photo Enrollment Canvas (HTML5 <canvas> Editor) ───
  function renderEnrollCanvas(body, footer) {
    var d = ac.data || {};
    var people = Array.isArray(d.existing_identities) ? d.existing_identities : [];
    var groups = Array.isArray(d.people_groups) ? d.people_groups : [];

    body.innerHTML =
      '<section class="ac-section">' +
      '  <div class="ac-section-head">' +
      '    <span class="ac-section-label">' + AC_ICONS.crop + '<span>Photo Editor &amp; Face Crop</span></span>' +
      '    <div class="ac-photo-controls">' +
      '      <label class="ac-btn ac-btn-secondary ac-btn-sm" style="cursor:pointer">' + AC_ICONS.upload + '<span>Upload</span><input type="file" id="ac-enr-file" accept="image/*" style="display:none"/></label>' +
      '      <button type="button" class="ac-btn ac-btn-secondary ac-btn-sm" id="ac-rot-l" title="Rotate Left 90°">' + AC_ICONS.rotL + '<span>90°</span></button>' +
      '      <button type="button" class="ac-btn ac-btn-secondary ac-btn-sm" id="ac-rot-r" title="Rotate Right 90°">' + AC_ICONS.rotR + '<span>90°</span></button>' +
      '      <button type="button" class="ac-btn ac-btn-secondary ac-btn-sm" id="ac-crop-reset">Reset</button>' +
      '      <button type="button" class="ac-btn ac-btn-secondary ac-btn-sm" id="ac-crop-apply">Apply Crop</button>' +
      '    </div>' +
      '  </div>' +
      '  <div class="ac-canvas-stage" id="ac-canvas-stage">' +
      '    <canvas id="ac-editor-canvas" width="420" height="260"></canvas>' +
      '    <div class="ac-dropzone-empty" id="ac-no-img-hint">' +
      AC_ICONS.imageLg +
      '      <strong>Upload, drop, or press Ctrl+V to paste a photo</strong>' +
      '      <span data-ac-face-model-sub="1">JPEG, PNG, WEBP · YuNet 5-point aligned for ' + esc(ac.faceModelLabel) + '</span>' +
      '    </div>' +
      '  </div>' +
      '  <div class="ac-slider-row">' +
      '    <div class="ac-slider-item">' +
      '      <div class="ac-slider-head"><span>Brightness</span><span id="ac-bri-v">100%</span></div>' +
      '      <input type="range" class="ac-slim-range" id="ac-bri" min="50" max="160" value="100"/>' +
      '    </div>' +
      '    <div class="ac-slider-item">' +
      '      <div class="ac-slider-head"><span>Contrast</span><span id="ac-con-v">100%</span></div>' +
      '      <input type="range" class="ac-slim-range" id="ac-con" min="50" max="160" value="100"/>' +
      '    </div>' +
      '  </div>' +
      '  <div id="ac-crop-status" class="ac-crop-status" style="display:none"></div>' +
      '</section>' +
      '<section class="ac-section">' +
      '  <div class="ac-section-head">' +
      '    <span class="ac-section-label">' + AC_ICONS.users + '<span>Identity &amp; Group Folder</span></span>' +
      '  </div>' +
      '  <div class="ac-radio-row">' +
      '    <label class="ac-radio-opt ac-selected" id="ac-lbl-new"><input type="radio" name="ac-enr-mode" value="new" checked/> New Person</label>' +
      '    <label class="ac-radio-opt" id="ac-lbl-exist"><input type="radio" name="ac-enr-mode" value="existing"/> Existing Enrolled Person</label>' +
      '  </div>' +
      '  <div class="ac-form-grid">' +
      '    <div class="ac-field arkib-field" id="ac-new-name-wrap"><label for="ac-enr-name">Full Name <span class="ac-req">*</span></label><input id="ac-enr-name" class="ac-input" placeholder="e.g. Datuk Seri …" value="' + esc(d.suggested_identity || '') + '"/></div>' +
      '    <div class="ac-field arkib-field" id="ac-exist-name-wrap" style="display:none;grid-column:1 / -1"><label for="ac-enr-existing">Select Enrolled Person <span class="ac-req">*</span></label>' +
      '      <select id="ac-enr-existing" class="ac-select">' +
      '        <option value="">— Choose person —</option>' +
      people.map(function (n) { return '<option value="' + esc(n) + '">' + esc(n) + '</option>'; }).join('') +
      '      </select>' +
      '    </div>' +
      '    <div class="ac-field" id="ac-group-wrap"><label for="ac-enr-group">Group Folder</label>' +
      '      <select id="ac-enr-group" class="ac-select">' +
      '        <option value="">Unassigned</option>' +
      groups.map(function (g) { return '<option value="' + esc(g.slug || g.name) + '">' + esc(g.name) + '</option>'; }).join('') +
      '      </select>' +
      '    </div>' +
      '  </div>' +
      '  <div id="ac-exist-info-note" class="ac-crop-status" style="display:none;margin-top:8px">' + AC_ICONS.check + '<span>Existing profile detected — only the new face photo will be added; existing Group Folder, Public Details, and Private Details will remain unchanged.</span></div>' +
      '</section>' +
      '<section class="ac-section" id="ac-enr-details-sec" style="gap:10px">' +
      '  <div class="ac-disclosure ac-open" id="ac-disc-public">' +
      '    <button type="button" class="ac-disclosure-trigger" aria-expanded="true">' +
      '      <span class="ac-disclosure-left">' + AC_ICONS.globe + '<span>Public Details</span><span class="ac-disclosure-hint">Visible in Chat</span></span>' +
      AC_ICONS.chevronDown +
      '    </button>' +
      '    <div class="ac-disclosure-body">' +
      '      <div class="ac-form-grid">' +
      '        <div class="ac-field"><label for="ac-pub-desc">Description / Role</label><input id="ac-pub-desc" class="ac-input" placeholder="e.g. Archivist, Official Event"/></div>' +
      '        <div class="ac-field"><label for="ac-pub-loc">Location</label><input id="ac-pub-loc" class="ac-input" placeholder="e.g. Arkib Negara Malaysia"/></div>' +
      '        <div class="ac-field"><label for="ac-pub-photog">Photograph By</label><input id="ac-pub-photog" class="ac-input" placeholder="Photographer name"/></div>' +
      '        <div class="ac-field"><label for="ac-pub-date">Date</label><input id="ac-pub-date" class="ac-input" placeholder="YYYY-MM-DD"/></div>' +
      '      </div>' +
      '      <div class="ac-field"><label for="ac-enr-notes">Notes</label><input id="ac-enr-notes" class="ac-input" placeholder="Optional notes…"/></div>' +
      '    </div>' +
      '  </div>' +
      '  <div class="ac-disclosure" id="ac-disc-private">' +
      '    <button type="button" class="ac-disclosure-trigger" aria-expanded="false">' +
      '      <span class="ac-disclosure-left">' + AC_ICONS.lock + '<span>Private Details</span><span class="ac-disclosure-hint">Admin Only · Hidden from Chat</span></span>' +
      AC_ICONS.chevronDown +
      '    </button>' +
      '    <div class="ac-disclosure-body">' +
      '      <div class="ac-form-grid">' +
      '        <div class="ac-field"><label for="ac-priv-nokp">No. KP / NRIC</label><input id="ac-priv-nokp" class="ac-input" placeholder="e.g. 880101-14-XXXX"/></div>' +
      '        <div class="ac-field"><label for="ac-priv-phone">No. Telefon / Phone</label><input id="ac-priv-phone" class="ac-input" placeholder="e.g. +6012-XXXXXXX"/></div>' +
      '        <div class="ac-field"><label for="ac-priv-email">Emel / Email</label><input id="ac-priv-email" class="ac-input" placeholder="name@domain.my"/></div>' +
      '        <div class="ac-field"><label for="ac-priv-dob">Tarikh Lahir / DOB</label><input id="ac-priv-dob" class="ac-input" placeholder="YYYY-MM-DD"/></div>' +
      '      </div>' +
      '      <div class="ac-field"><label for="ac-priv-addr">Alamat / Address</label><input id="ac-priv-addr" class="ac-input" placeholder="Home address (restricted)"/></div>' +
      '    </div>' +
      '  </div>' +
      '</section>';

    footer.innerHTML =
      '<span class="ac-footer-note">' +
      (ac.isAdmin ? 'Admin session · enrolls face vector &amp; profile directly' : 'Guest mode · submits REQ-* for Admin approval') +
      '</span>' +
      '<button type="button" class="ac-btn ac-btn-primary" id="ac-enr-submit" disabled>' +
      (ac.isAdmin ? 'Enroll Now' : 'Submit Enrollment for Approval') +
      '</button>';

    bindDisclosures(body);

    function findExistingPersonMatch(rawName) {
      var clean = String(rawName || '').trim().toLowerCase();
      if (!clean) return '';
      for (var i = 0; i < people.length; i++) {
        if (String(people[i] || '').trim().toLowerCase() === clean) {
          return people[i];
        }
      }
      return '';
    }

    function syncEnrollSubmitState() {
      var subBtn = document.getElementById('ac-enr-submit');
      if (!subBtn) return;
      var hasPhoto = !!(ac.enrollImg || ac.enrollImgSrc || ac.croppedDataUrl);
      var nameIn = document.getElementById('ac-enr-name');
      var exSel = document.getElementById('ac-enr-existing');
      var hasIdentity = ac.enrollMode === 'existing'
        ? !!(exSel && String(exSel.value || '').trim())
        : !!(nameIn && String(nameIn.value || '').trim());
      subBtn.disabled = !(hasPhoto && hasIdentity);
    }

    function syncEnrollModeUi() {
      var nameInput = document.getElementById('ac-enr-name');
      var matchedExisting = ac.enrollMode === 'new' && nameInput ? findExistingPersonMatch(nameInput.value) : '';
      var skipDetails = ac.enrollMode === 'existing' || !!matchedExisting;

      var newWrap = document.getElementById('ac-new-name-wrap');
      var existWrap = document.getElementById('ac-exist-name-wrap');
      var groupWrap = document.getElementById('ac-group-wrap');
      var detailsSec = document.getElementById('ac-enr-details-sec');
      var existNote = document.getElementById('ac-exist-info-note');
      var ln = document.getElementById('ac-lbl-new');
      var le = document.getElementById('ac-lbl-exist');

      if (newWrap) {
        newWrap.style.display = ac.enrollMode === 'new' ? 'flex' : 'none';
        newWrap.style.gridColumn = (ac.enrollMode === 'new' && skipDetails) ? '1 / -1' : '';
      }
      if (existWrap) existWrap.style.display = ac.enrollMode === 'existing' ? 'flex' : 'none';
      if (groupWrap) groupWrap.style.display = skipDetails ? 'none' : 'flex';
      if (detailsSec) detailsSec.style.display = skipDetails ? 'none' : 'flex';
      if (existNote) existNote.style.display = skipDetails ? 'flex' : 'none';
      if (ln) ln.classList.toggle('ac-selected', ac.enrollMode === 'new');
      if (le) le.classList.toggle('ac-selected', ac.enrollMode === 'existing');
      syncEnrollSubmitState();
    }

    // Toggle New vs Existing Person
    body.querySelectorAll('input[name="ac-enr-mode"]').forEach(function (rad) {
      rad.addEventListener('change', function () {
        ac.enrollMode = rad.value;
        syncEnrollModeUi();
      });
    });
    var enrNameField = document.getElementById('ac-enr-name');
    if (enrNameField) {
      enrNameField.addEventListener('input', syncEnrollModeUi);
    }
    var enrExistSel = document.getElementById('ac-enr-existing');
    if (enrExistSel) {
      enrExistSel.addEventListener('change', syncEnrollSubmitState);
    }
    syncEnrollModeUi();

    // HTML5 Canvas Editor + Drag-and-Drop Photo Dropzone
    var stage = document.getElementById('ac-canvas-stage');
    var canvas = document.getElementById('ac-editor-canvas');
    var ctx = canvas.getContext('2d');
    var fileIn = document.getElementById('ac-enr-file');

    function drawEditor() {
      var img = ac.enrollImg;
      if (!img) {
        ctx.clearRect(0, 0, canvas.width, canvas.height);
        if (stage) stage.classList.remove('ac-has-image');
        syncEnrollSubmitState();
        return;
      }
      if (stage) stage.classList.add('ac-has-image');
      syncEnrollSubmitState();
      var rot = ((ac.rotateDeg % 360) + 360) % 360;
      var swapped = (rot === 90 || rot === 270);
      var srcW = swapped ? img.naturalHeight : img.naturalWidth;
      var srcH = swapped ? img.naturalWidth : img.naturalHeight;
      var maxW = 460;
      var maxH = 300;
      var scale = Math.min(maxW / Math.max(1, srcW), maxH / Math.max(1, srcH), 1);
      var cw = Math.max(120, Math.round(srcW * scale));
      var ch = Math.max(100, Math.round(srcH * scale));
      if (canvas.width !== cw || canvas.height !== ch) {
        canvas.width = cw;
        canvas.height = ch;
      }

      ctx.save();
      ctx.clearRect(0, 0, cw, ch);
      ctx.filter = 'brightness(' + ac.brightness + '%) contrast(' + ac.contrast + '%)';
      ctx.translate(cw / 2, ch / 2);
      ctx.rotate((rot * Math.PI) / 180);
      var drawW = swapped ? ch : cw;
      var drawH = swapped ? cw : ch;
      ctx.drawImage(img, -drawW / 2, -drawH / 2, drawW, drawH);
      ctx.restore();

      if (!ac.cropRect) {
        // Default to 100% full image so full archival photo is preserved; backend auto-crops face for the vector DB
        ac.cropRect = { x: 0, y: 0, w: cw, h: ch };
      }

      // Dim outside crop rectangle & draw clean Royal Blue crop border + handle
      var c = ac.cropRect;
      ctx.save();
      ctx.fillStyle = 'rgba(2, 6, 23, 0.52)';
      if (c.y > 0) ctx.fillRect(0, 0, cw, c.y);
      if (c.y + c.h < ch) ctx.fillRect(0, c.y + c.h, cw, ch - (c.y + c.h));
      if (c.x > 0) ctx.fillRect(0, c.y, c.x, c.h);
      if (c.x + c.w < cw) ctx.fillRect(c.x + c.w, c.y, cw - (c.x + c.w), c.h);
      ctx.strokeStyle = '#2563eb';
      ctx.lineWidth = 2;
      ctx.strokeRect(c.x + 1, c.y + 1, Math.max(1, c.w - 2), Math.max(1, c.h - 2));
      ctx.fillStyle = '#2563eb';
      ctx.fillRect(c.x + c.w - 10, c.y + c.h - 10, 10, 10);
      ctx.restore();
    }

    function exportCroppedDataUrl() {
      var img = ac.enrollImg;
      if (!img) return '';
      var rot = ((ac.rotateDeg % 360) + 360) % 360;
      var swapped = (rot === 90 || rot === 270);
      var fullW = swapped ? img.naturalHeight : img.naturalWidth;
      var fullH = swapped ? img.naturalWidth : img.naturalHeight;
      var off = document.createElement('canvas');
      off.width = fullW;
      off.height = fullH;
      var octx = off.getContext('2d');
      octx.filter = 'brightness(' + ac.brightness + '%) contrast(' + ac.contrast + '%)';
      octx.translate(fullW / 2, fullH / 2);
      octx.rotate((rot * Math.PI) / 180);
      octx.drawImage(img, -img.naturalWidth / 2, -img.naturalHeight / 2);

      var c = ac.cropRect || { x: 0, y: 0, w: canvas.width, h: canvas.height };
      var scaleX = fullW / Math.max(1, canvas.width);
      var scaleY = fullH / Math.max(1, canvas.height);
      var sx = Math.max(0, Math.round(c.x * scaleX));
      var sy = Math.max(0, Math.round(c.y * scaleY));
      var sw = Math.max(24, Math.min(fullW - sx, Math.round(c.w * scaleX)));
      var sh = Math.max(24, Math.min(fullH - sy, Math.round(c.h * scaleY)));

      var out = document.createElement('canvas');
      var maxSide = 1024;
      var outScale = Math.min(1, maxSide / Math.max(sw, sh));
      out.width = Math.max(24, Math.round(sw * outScale));
      out.height = Math.max(24, Math.round(sh * outScale));
      out.getContext('2d').drawImage(off, sx, sy, sw, sh, 0, 0, out.width, out.height);
      return out.toDataURL('image/jpeg', 0.92);
    }

    function loadEditorImage(src) {
      var img = new Image();
      img.crossOrigin = 'use-credentials';
      img.onload = function () {
        ac.enrollImg = img;
        ac.cropRect = null;
        ac.croppedDataUrl = '';
        drawEditor();
      };
      img.onerror = function () {
        ac.enrollImg = null;
        drawEditor();
      };
      img.src = src;
    }

    function readPhotoFile(f) {
      if (!f || (f.type && f.type.indexOf('image/') !== 0)) return;
      var reader = new FileReader();
      reader.onload = function () { loadEditorImage(reader.result); };
      reader.readAsDataURL(f);
    }

    if (ac.enrollImgSrc) loadEditorImage(ac.enrollImgSrc);
    else drawEditor();

    // Click empty dropzone to browse + drag-and-drop image support
    if (stage) {
      stage.addEventListener('click', function () {
        if (!ac.enrollImg && fileIn) fileIn.click();
      });
      stage.addEventListener('dragover', function (e) {
        e.preventDefault();
        stage.classList.add('ac-dragover');
      });
      stage.addEventListener('dragleave', function () {
        stage.classList.remove('ac-dragover');
      });
      stage.addEventListener('drop', function (e) {
        e.preventDefault();
        stage.classList.remove('ac-dragover');
        var f = e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0];
        if (f) readPhotoFile(f);
      });
    }

    // Drag / resize crop box on canvas
    function canvasPos(ev) {
      var r = canvas.getBoundingClientRect();
      return {
        x: (ev.clientX - r.left) * (canvas.width / Math.max(1, r.width)),
        y: (ev.clientY - r.top) * (canvas.height / Math.max(1, r.height))
      };
    }
    canvas.addEventListener('mousedown', function (ev) {
      if (!ac.enrollImg || !ac.cropRect) return;
      var p = canvasPos(ev);
      var c = ac.cropRect;
      var nearCorner = Math.abs(p.x - (c.x + c.w)) <= 16 && Math.abs(p.y - (c.y + c.h)) <= 16;
      var inside = p.x >= c.x && p.x <= c.x + c.w && p.y >= c.y && p.y <= c.y + c.h;
      ac.dragMode = nearCorner ? 'resize' : (inside ? 'move' : 'new');
      ac.dragStart = p;
      ac.cropStart = { x: c.x, y: c.y, w: c.w, h: c.h };
    });
    window.addEventListener('mousemove', function (ev) {
      if (!ac.dragMode || !ac.open || ac.mode !== 'enroll') return;
      var p = canvasPos(ev);
      var s = ac.cropStart;
      var dx = p.x - ac.dragStart.x;
      var dy = p.y - ac.dragStart.y;
      if (ac.dragMode === 'move') {
        ac.cropRect = {
          x: Math.max(0, Math.min(canvas.width - s.w, s.x + dx)),
          y: Math.max(0, Math.min(canvas.height - s.h, s.y + dy)),
          w: s.w,
          h: s.h
        };
      } else if (ac.dragMode === 'resize') {
        ac.cropRect = {
          x: s.x,
          y: s.y,
          w: Math.max(36, Math.min(canvas.width - s.x, s.w + dx)),
          h: Math.max(36, Math.min(canvas.height - s.y, s.h + dy))
        };
      } else {
        var nx = Math.max(0, Math.min(ac.dragStart.x, p.x));
        var ny = Math.max(0, Math.min(ac.dragStart.y, p.y));
        ac.cropRect = {
          x: nx,
          y: ny,
          w: Math.max(32, Math.min(canvas.width - nx, Math.abs(dx))),
          h: Math.max(32, Math.min(canvas.height - ny, Math.abs(dy)))
        };
      }
      drawEditor();
    });
    window.addEventListener('mouseup', function () { ac.dragMode = null; });

    fileIn.addEventListener('change', function (e) {
      var f = e.target.files && e.target.files[0];
      if (f) readPhotoFile(f);
    });
    document.getElementById('ac-rot-l').onclick = function () { ac.rotateDeg -= 90; ac.cropRect = null; drawEditor(); };
    document.getElementById('ac-rot-r').onclick = function () { ac.rotateDeg += 90; ac.cropRect = null; drawEditor(); };
    document.getElementById('ac-crop-reset').onclick = function () {
      ac.rotateDeg = 0; ac.brightness = 100; ac.contrast = 100; ac.cropRect = null; ac.croppedDataUrl = '';
      document.getElementById('ac-bri').value = 100; document.getElementById('ac-bri-v').textContent = '100%';
      document.getElementById('ac-con').value = 100; document.getElementById('ac-con-v').textContent = '100%';
      var st = document.getElementById('ac-crop-status'); if (st) st.style.display = 'none';
      drawEditor();
    };
    document.getElementById('ac-bri').addEventListener('input', function (e) {
      ac.brightness = parseInt(e.target.value, 10) || 100;
      document.getElementById('ac-bri-v').textContent = ac.brightness + '%';
      drawEditor();
    });
    document.getElementById('ac-con').addEventListener('input', function (e) {
      ac.contrast = parseInt(e.target.value, 10) || 100;
      document.getElementById('ac-con-v').textContent = ac.contrast + '%';
      drawEditor();
    });
    document.getElementById('ac-crop-apply').onclick = function () {
      if (!ac.enrollImg) { acToast('Load or paste a photo first.', false); return; }
      ac.croppedDataUrl = exportCroppedDataUrl();
      var st = document.getElementById('ac-crop-status');
      if (st) { st.style.display = 'flex'; st.innerHTML = AC_ICONS.check + '<span>Crop &amp; adjustments locked for submission.</span>'; }
      acToast('Crop applied — ready to submit.', true);
    };

    // Allow Ctrl+V image paste straight into Enrollment Canvas
    ac._loadEditorImage = loadEditorImage;

    function notifyChatAfterEnrollment(messageText) {
      var clean = String(messageText || '').trim();
      if (!clean) return false;
      var ta = document.getElementById('prompt-textarea') ||
        document.querySelector('form textarea:not(#rf-admin-stage textarea):not(#ac-drawer textarea)');
      if (!ta) return false;
      if (ta.tagName === 'TEXTAREA' || ta.tagName === 'INPUT') {
        var setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value');
        if (setter && setter.set) setter.set.call(ta, clean);
        else ta.value = clean;
        ta.dispatchEvent(new Event('input', { bubbles: true }));
        ta.dispatchEvent(new Event('change', { bubbles: true }));
      } else if (ta.isContentEditable) {
        ta.textContent = clean;
        ta.dispatchEvent(new Event('input', { bubbles: true }));
      }
      ta.focus();
      setTimeout(function () {
        var form = ta.closest && ta.closest('form');
        var sendBtn = (form && form.querySelector('button[data-testid="send-button"]:not(:disabled), button[type="submit"]:not(:disabled)')) ||
          document.querySelector('button[data-testid="send-button"]:not(:disabled)');
        if (sendBtn) {
          sendBtn.click();
        } else {
          ta.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true }));
        }
      }, 100);
      return true;
    }

    // Submit Enrollment
    document.getElementById('ac-enr-submit').onclick = async function () {
      var btn = this;
      var isExist = ac.enrollMode === 'existing';
      var existingEl = document.getElementById('ac-enr-existing');
      var newNameEl = document.getElementById('ac-enr-name');
      if (window.ArkibForm) {
        window.ArkibForm.clearFieldError(existingEl);
        window.ArkibForm.clearFieldError(newNameEl);
      }
      var existingId = isExist && existingEl ? existingEl.value.trim() : '';
      var newName = !isExist && newNameEl ? newNameEl.value.trim() : '';
      if (!isExist && newName) {
        var matchedName = findExistingPersonMatch(newName);
        if (matchedName) {
          isExist = true;
          existingId = matchedName;
          newName = '';
        }
      }
      var target = existingId || newName;
      if (!target) {
        var targetEl = isExist ? existingEl : newNameEl;
        if (window.ArkibForm && targetEl) {
          window.ArkibForm.setFieldError(targetEl, isExist ? 'Please select an enrolled person.' : 'Full name is required before submitting enrollment.');
          targetEl.focus();
        } else {
          acToast('Please enter or select a person name.', false);
        }
        return;
      }
      var imgB64 = ac.croppedDataUrl || (ac.enrollImg ? exportCroppedDataUrl() : '');
      if (!imgB64 && (!ac.sessionId || ac.sessionId === 'new')) {
        acToast('Upload or paste a photo first.', false);
        return;
      }

      var groupSel = document.getElementById('ac-enr-group');
      var groupVal = isExist ? '' : (groupSel ? groupSel.value : '');
      var groupLabel = (!isExist && groupSel && groupSel.selectedIndex > 0)
        ? (groupSel.options[groupSel.selectedIndex].textContent || '').trim()
        : '';

      var pub = isExist ? {} : {
        description: document.getElementById('ac-pub-desc').value.trim(),
        location: document.getElementById('ac-pub-loc').value.trim(),
        photograph_by: document.getElementById('ac-pub-photog').value.trim(),
        date: document.getElementById('ac-pub-date').value.trim()
      };
      var priv = isExist ? {} : {
        no_kp: document.getElementById('ac-priv-nokp').value.trim(),
        phone: document.getElementById('ac-priv-phone').value.trim(),
        email: document.getElementById('ac-priv-email').value.trim(),
        dob: document.getElementById('ac-priv-dob').value.trim(),
        address: document.getElementById('ac-priv-addr').value.trim()
      };
      var notesVal = isExist ? '' : document.getElementById('ac-enr-notes').value.trim();

      btn.disabled = true;
      try {
        var r = await acApi('/canvas/api/submit-enrollment', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            session_id: ac.sessionId,
            image_base64: imgB64,
            identity_name: newName,
            existing_identity: existingId || null,
            group_folder: groupVal,
            public_fields: pub,
            private_fields: priv,
            notes: notesVal
          })
        });
        if (r.ok && r.data) {
          var finalName = r.data.identity || target;
          var chatSummary = '';
          if (r.data.is_admin) {
            if (isExist) {
              acToast('Added new photo to existing profile: ' + finalName, true);
              chatSummary = 'I have just added a new face photo to the existing profile of "' + finalName + '" via Identity Enrollment (existing Group Folder, Public Details, and Private Details were kept unchanged). Please confirm the updated profile.';
            } else {
              acToast('Enrolled directly: ' + finalName, true);
              chatSummary = 'I have just enrolled a new identity "' + finalName + '"' + (groupLabel ? ' in group "' + groupLabel + '"' : '') + ' via Identity Enrollment. Please confirm the newly enrolled profile details.';
            }
          } else {
            var reqId = r.data.request_id || 'REQ';
            acToast('Submitted for Admin approval: ' + reqId + ' (' + finalName + ')', true);
            chatSummary = 'I have submitted an identity enrollment request (' + reqId + ') for "' + finalName + '" via Identity Enrollment for Admin approval. Please confirm the submission status.';
          }
          closeCanvas();
          setTimeout(function () {
            notifyChatAfterEnrollment(chatSummary);
          }, 150);
        } else {
          acToast('Error: ' + (r.data && r.data.reason || 'Enrollment failed'), false);
        }
      } catch (err) {
        acToast('Error: ' + err.message, false);
      } finally {
        btn.disabled = false;
      }
    };
  }

  window.ArkibOpenCanvas = openCanvas;
  window.ArkibCloseCanvas = closeCanvas;

  // Immediately update Canvas role badge & restricted tabs on Admin Portal sign-in / sign-out without full reload
  window.addEventListener('arkib-admin-auth-changed', function (ev) {
    var isAuthed = !!(ev && ev.detail && ev.detail.authed);
    ac.isAdmin = isAuthed;
    var pill = document.getElementById('ac-role-pill');
    var pillLbl = document.getElementById('ac-role-label');
    if (pill) pill.className = 'ac-role-pill' + (isAuthed ? ' ac-admin' : '');
    if (pillLbl) pillLbl.textContent = isAuthed ? 'Staff · Direct Commit' : 'Guest · Staged Approval';
    var enrollTab = document.querySelector('#ac-mode-tabs [data-ac-mode="enroll"]');
    if (enrollTab) enrollTab.style.display = isAuthed ? '' : 'none';
    if (ac.open) {
      loadSession(ac.mode, ac.sessionId);
    }
  });

  // ─── Rail Quick-Toggle Button & Global #arkib-canvas:<mode>:<id> Router ───
  function createCanvasRailButton() {
    var btn = document.createElement('button');
    btn.type = 'button';
    btn.id = RAIL_BTN_ID;
    btn.setAttribute('data-testid', 'nav-panel-arkib-canvas');
    btn.setAttribute('aria-label', 'Arkib Canvas');
    btn.setAttribute('aria-pressed', ac.open ? 'true' : 'false');
    btn.className = 'ac-rail-btn flex h-9 w-9 items-center justify-center rounded-lg transition-colors' + (ac.open ? ' ac-active' : '');
    btn.innerHTML =
      '<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="h-5 w-5" aria-hidden="true">' +
      '<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M12 3v18"/>' +
      '</svg>' +
      '<span class="rf-rail-tooltip">Arkib Canvas</span>';
    btn.addEventListener('mouseenter', function () {
      var tip = btn.querySelector('.rf-rail-tooltip');
      if (!tip) return;
      var rect = btn.getBoundingClientRect();
      tip.style.top = Math.round(rect.top + rect.height / 2 - (tip.offsetHeight || 28) / 2) + 'px';
      tip.style.left = Math.round(rect.right + 12) + 'px';
    });
    btn.addEventListener('click', function (ev) {
      ev.preventDefault();
      ev.stopPropagation();
      if (ac.open) closeCanvas();
      else openCanvas(ac.mode || 'ocr', 'new', false);
    });
    return btn;
  }

  // Contextual-only Canvas: remove global persistent chat rail toggle so Canvas never appears as an
  // empty 3-tab drawer on unrelated chats. Staff can still launch Canvas from contextual links or Admin Portal.
  function mountCanvasButton() {
    var existing = document.getElementById(RAIL_BTN_ID);
    if (existing) existing.remove();
  }

  // Intercept any chat link matching `#arkib-canvas:<mode>:<id>` -> opens ONLY that specific workbench!
  document.addEventListener('click', function (ev) {
    var target = ev.target && ev.target.closest ? ev.target.closest('button, a') : null;
    if (target) {
      var tid = target.getAttribute('data-testid') || '';
      if (tid === 'new-chat-button' || tid === 'nav-new-chat-button') {
        if (ac.open) closeCanvas();
        return;
      }
    }
    var a = ev.target && ev.target.closest ? ev.target.closest('a[href*="#arkib-canvas:"]') : null;
    if (!a) return;
    var parsed = parseCanvasHash(a.getAttribute('href') || '');
    if (!parsed) return;
    ev.preventDefault();
    ev.stopPropagation();
    openCanvas(parsed.mode, parsed.id, true);
  }, true);

  window.addEventListener('hashchange', function () {
    var parsed = parseCanvasHash(window.location.hash || '');
    if (parsed) openCanvas(parsed.mode, parsed.id, true);
  });

  // Automatically close & wipe Canvas whenever user switches conversations or starts a New Chat (/c/new)
  setInterval(function () {
    if (window.location.pathname !== ac.lastPathname) {
      ac.lastPathname = window.location.pathname;
      if (ac.open) closeCanvas();
    }
  }, 450);

  document.addEventListener('paste', function (ev) {
    if (!ac.open || ac.mode !== 'enroll' || !ac._loadEditorImage) return;
    var cd = ev.clipboardData || window.clipboardData;
    if (!cd || !cd.items) return;
    for (var i = 0; i < cd.items.length; i++) {
      var item = cd.items[i];
      if (item && item.type && item.type.indexOf('image/') === 0) {
        var f = item.getAsFile();
        if (f) {
          ev.preventDefault();
          var reader = new FileReader();
          reader.onload = function () { ac._loadEditorImage(reader.result); acToast('Photo pasted into Enrollment Canvas', true); };
          reader.readAsDataURL(f);
          return;
        }
      }
    }
  });

  // ─── Mode 3: Interactive Before & After Comparison Studio ─────────────────
  function renderCompareCanvas(body, footer) {
    var d = ac.data || {};
    var docs = Array.isArray(d.documents) ? d.documents : [];
    var hasImages = !!(d.before_image_url && d.after_image_url);
    var consRows = Array.isArray(d.conservation_metrics) ? d.conservation_metrics : [];
    var metaRows = Array.isArray(d.intake_metadata) ? d.intake_metadata : [];
    var pagesInfo = d.document_pages || null;
    var jawiPages = d.jawi_pages || null;
    var fidelity = d.migration_fidelity && typeof d.migration_fidelity === 'object' ? d.migration_fidelity : null;

    function statusPill(st) {
      var s = String(st || '');
      var lc = s.toLowerCase();
      var cls = (lc.indexOf('improv') !== -1 || lc === 'added' || lc === 'pass' || lc === 'preserved' || lc === 'high fidelity' || lc === 'verified new')
        ? 'ac-pill-ok'
        : (lc === 'removed' || lc === 'degraded' || lc === 'review' || lc.indexOf('stripped') !== -1 || lc.indexOf('major') !== -1)
          ? 'ac-pill-crit'
          : (lc === 'updated' || lc === 'changed' || lc === 'enhanced' || lc === 'resized' || lc.indexOf('minor') !== -1)
            ? 'ac-pill-warn'
            : 'ac-pill-muted';
      return '<span class="ac-st-pill ' + cls + '">' + esc(s || '—') + '</span>';
    }

    function renderTokenStream(tokens) {
      if (!Array.isArray(tokens) || !tokens.length) return '<span style="opacity:.6">(empty)</span>';
      return tokens.map(function (t) {
        if (t.kind === 'del') return '<span class="ac-tok-del">' + esc(t.text) + '</span>';
        if (t.kind === 'add') return '<span class="ac-tok-add">' + esc(t.text) + '</span>';
        return esc(t.text);
      }).join(' ');
    }

    function renderChangedPagesSection(pgObj, headingIcon, headingLabel, forceRtl) {
      if (!pgObj || !Number(pgObj.total_pages || 0)) return '';
      var changed = Array.isArray(pgObj.changed_pages) ? pgObj.changed_pages : [];
      var total = Number(pgObj.total_pages || 0);
      var unchangedCnt = Number(pgObj.unchanged_page_count || 0);
      var isUnified = ac.compareDiffMode === 'unified';
      var covPill = (typeof d.dbp_coverage_before === 'number' && typeof d.dbp_coverage_after === 'number')
        ? '<span class="ac-st-pill ac-pill-ok">DBP Coverage: ' + d.dbp_coverage_before.toFixed(1) + '% → ' + d.dbp_coverage_after.toFixed(1) + '%</span>'
        : '';
      var hijriPill = (d.hijri_date && d.gregorian_date_masihi)
        ? '<span class="ac-st-pill ac-pill-gold">' + esc(d.hijri_date) + ' → ' + esc(d.gregorian_date_masihi) + '</span>'
        : '';
      var badge = '<span class="ac-st-pill ac-pill-ok">Showing ' + changed.length + ' changed page(s) of ' + total + (unchangedCnt > 0 ? ' · ' + unchangedCnt + ' unchanged hidden' : '') + '</span>';
      var toggleBar =
        '<div class="ac-diff-toolbar">' +
        '  <div class="ac-seg-group">' +
        '    <button type="button" class="ac-seg-btn' + (!isUnified ? ' active' : '') + '" data-ac-cdm="side">Side-by-Side Diff</button>' +
        '    <button type="button" class="ac-seg-btn' + (isUnified ? ' active' : '') + '" data-ac-cdm="unified">Unified Diff</button>' +
        '  </div>' +
        '  <div class="ac-diff-pills">' + covPill + hijriPill + badge + '</div>' +
        '</div>';

      if (!changed.length) {
        return '<section class="ac-section"><div class="ac-section-head"><span class="ac-section-label">' + headingIcon + '<span>' + esc(headingLabel) + '</span></span></div>' + toggleBar +
          '<div class="ac-crop-status">' + AC_ICONS.check + '<span>Original and Latest pages are identical — no text differences found.</span></div></section>';
      }
      return '<section class="ac-section"><div class="ac-section-head"><span class="ac-section-label">' + headingIcon + '<span>' + esc(headingLabel) + '</span></span></div>' + toggleBar +
        changed.map(function (pg) {
          var rtlCls = (forceRtl || pg.is_rtl) ? ' ac-diff-rtl' : '';
          var uniTokens = Array.isArray(pg.unified_tokens) && pg.unified_tokens.length
            ? pg.unified_tokens
            : (pg.before_tokens || []).concat(pg.after_tokens || []);
          var contentHtml = isUnified
            ? '<div class="ac-diff-pane"><div class="ac-diff-pane-lbl">' + (forceRtl || pg.is_rtl ? 'Unified Diff · Jawi (RTL)' : 'Unified Diff · Standard Bahasa Malaysia (Rumi)') + ' · Page ' + Number(pg.page || 1) + '</div><div class="ac-diff-pane-body' + rtlCls + '">' + renderTokenStream(uniTokens) + '</div></div>'
            : '<div class="ac-diff-pair">' +
              '<div class="ac-diff-pane"><div class="ac-diff-pane-lbl">' + (forceRtl || pg.is_rtl ? 'Before · Raw OCR (Jawi RTL)' : 'Before · Original') + ' (Page ' + Number(pg.page || 1) + ')</div><div class="ac-diff-pane-body' + rtlCls + '">' + renderTokenStream(pg.before_tokens) + '</div></div>' +
              '<div class="ac-diff-pane"><div class="ac-diff-pane-lbl">' + (forceRtl || pg.is_rtl ? 'After · Corrected (Jawi RTL)' : 'After · Latest') + ' (Page ' + Number(pg.page || 1) + ')</div><div class="ac-diff-pane-body' + rtlCls + '">' + renderTokenStream(pg.after_tokens) + '</div></div>' +
              '</div>';
          return '<div class="ac-page-diff-block">' +
            '<div class="ac-page-diff-bar">' + AC_ICONS.fileText + '<span>Page ' + Number(pg.page || 1) + '</span>' + statusPill(pg.status) + '<span class="ac-muted-meta">' + Number(pg.word_changes || 0) + ' word change(s)</span></div>' +
            contentHtml + '</div>';
        }).join('') +
        '</section>';
    }

    // 1. Source Picker & Custom Dashed Dropzones
    var docOpts = '<option value="">— Select Archived Document (Original vs Latest) —</option>' +
      docs.map(function (doc) {
        var sel = d.document_slug && d.document_slug === doc.slug ? ' selected' : '';
        return '<option value="' + esc(doc.slug) + '"' + sel + '>' + esc(doc.title || doc.slug) + ' (' + Number(doc.revision_count || 0) + ' rev)</option>';
      }).join('');

    var docSectionHtml = (ac.isAdmin && docs.length)
      ? '<section class="ac-section">' +
        '  <div class="ac-section-head">' +
        '    <span class="ac-section-label">' + AC_ICONS.fileText + '<span>Select Archived Document</span></span>' +
        (d.title ? '<span class="ac-st-pill ac-pill-muted">' + esc(d.title) + '</span>' : '') +
        '  </div>' +
        '  <div class="ac-archive-select-row">' +
        '    <select class="ac-select" id="ac-cmp-doc-sel" style="flex:1">' + docOpts + '</select>' +
        '    <button type="button" class="ac-btn ac-btn-secondary ac-btn-tall" id="ac-cmp-doc-btn">Compare Original vs Latest</button>' +
        '  </div>' +
        '</section>'
      : '';

    var beforeLabelText = ac.cmpBeforeFile ? ac.cmpBeforeFile.name : 'Click or drop file here';
    var afterLabelText = ac.cmpAfterFile ? ac.cmpAfterFile.name : 'Click or drop file here';
    var uploadSectionHtml =
      '<section class="ac-section">' +
      '  <div class="ac-section-head">' +
      '    <span class="ac-section-label">' + AC_ICONS.upload + '<span>' + (docs.length ? 'Or Upload Files to Compare' : 'Upload Files to Compare') + '</span></span>' +
      (!docs.length && d.title ? '<span class="ac-st-pill ac-pill-muted">' + esc(d.title) + '</span>' : '') +
      '  </div>' +
      '  <div class="ac-cmp-upload-grid">' +
      '    <label class="ac-cmp-drop' + (ac.cmpBeforeFile ? ' ac-selected' : '') + '" id="ac-drop-before">' +
      AC_ICONS.uploadLg +
      '      <span class="ac-drop-title">Before · Original Image / File</span>' +
      '      <span class="ac-drop-sub" id="ac-drop-before-lbl">' + esc(beforeLabelText) + '</span>' +
      '      <input type="file" id="ac-cmp-before-in" accept=".jpg,.jpeg,.png,.webp,.bmp,.pdf,.docx,.txt,.md,.csv,.html,.xml,.json" style="display:none"/>' +
      '    </label>' +
      '    <label class="ac-cmp-drop' + (ac.cmpAfterFile ? ' ac-selected' : '') + '" id="ac-drop-after">' +
      AC_ICONS.uploadLg +
      '      <span class="ac-drop-title">After · Edited / Latest Image / File</span>' +
      '      <span class="ac-drop-sub" id="ac-drop-after-lbl">' + esc(afterLabelText) + '</span>' +
      '      <input type="file" id="ac-cmp-after-in" accept=".jpg,.jpeg,.png,.webp,.bmp,.pdf,.docx,.txt,.md,.csv,.html,.xml,.json" style="display:none"/>' +
      '    </label>' +
      '  </div>' +
      '</section>';

    // 2. Interactive Image Comparator (Split Slider | Side-by-Side)
    function parseDimsPair(str) {
      var m = String(str || '').match(/(\d+)\s*[x×]\s*(\d+)/i);
      return m ? [parseInt(m[1], 10), parseInt(m[2], 10)] : null;
    }

    function formatCompareLabel(rawLabel, isBefore, dataObj) {
      var raw = String(rawLabel || '').trim();
      var fid = (dataObj && dataObj.format_fidelity) || {};
      var bDims = parseDimsPair(fid.before_dimensions);
      var aDims = parseDimsPair(fid.after_dimensions);
      var dimsStr = isBefore
        ? (bDims ? bDims[0] + '×' + bDims[1] : '')
        : (aDims ? aDims[0] + '×' + aDims[1] : '');

      var lower = raw.toLowerCase();
      var stripped = raw
        .replace(/^(Original|Latest|Before|After)\s*[·:\-–]\s*/i, '')
        .replace(/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}__+/i, '')
        .replace(/^clipboard_\d+_/i, '')
        .replace(/_enhanced_[0-9a-f]{4,12}/gi, '')
        .replace(/\.[a-z0-9]{2,5}$/i, '')
        .replace(/[_\-]+/g, ' ')
        .trim();

      var isGenericName = !stripped || /^(image|img|photo|upload|file|clipboard|scan|temp|output|\d+)$/i.test(stripped);
      var isEnhancedFile = /enhanced|upscale|deyellow|denoise|jawi_ink|restore/i.test(lower);

      var scaleLabel = '';
      if (/upscale[_\s-]*4x|4x/i.test(lower)) scaleLabel = 'AI Super-Resolution (4×)';
      else if (/upscale[_\s-]*2x|2x/i.test(lower)) scaleLabel = 'AI Super-Resolution (2×)';
      else if (/deyellow/i.test(lower)) scaleLabel = 'De-Yellow & Color Restoration';
      else if (/jawi[_\s-]*ink/i.test(lower)) scaleLabel = 'Jawi Ink Contrast Boost';
      else if (/denoise/i.test(lower)) scaleLabel = 'Denoise & Sharpen';
      else if (!isBefore && bDims && aDims && bDims[0] > 0) {
        var ratio = aDims[0] / bDims[0];
        if (ratio >= 3.5) scaleLabel = 'AI Super-Resolution (4×)';
        else if (ratio >= 1.75) scaleLabel = 'AI Super-Resolution (2×)';
      } else if (isBefore && isEnhancedFile && bDims && aDims && bDims[0] > 0) {
        var invRatio = aDims[0] / bDims[0];
        if (invRatio >= 1.75 && invRatio <= 2.3) scaleLabel = 'AI Super-Resolution (2×)';
      }

      if (scaleLabel) {
        return dimsStr ? (scaleLabel + ' · ' + dimsStr) : scaleLabel;
      }
      if (isBefore) {
        if (isEnhancedFile) return 'Enhanced Version A' + (dimsStr ? ' · ' + dimsStr : '');
        if (!isGenericName) return 'Original · ' + stripped;
        return 'Original Image' + (dimsStr ? ' · ' + dimsStr : '');
      }
      if (isEnhancedFile) {
        return 'Enhanced Archival Image' + (dimsStr ? ' · ' + dimsStr : '');
      }
      if (!isGenericName) return 'Latest · ' + stripped;
      return 'Latest Version' + (dimsStr ? ' · ' + dimsStr : '');
    }

    var beforeFriendly = formatCompareLabel(d.before_label, true, d);
    var afterFriendly = formatCompareLabel(d.after_label, false, d);

    var imageStageHtml = '';
    if (hasImages) {
      var bUrl = apiUrl(d.before_image_url);
      var aUrl = apiUrl(d.after_image_url);
      var stageInner = '';
      if (ac.compareView === 'side') {
        stageInner =
          '<div class="ac-diff-pair">' +
          '<div class="ac-diff-pane"><div class="ac-diff-pane-lbl" title="' + esc(beforeFriendly) + '">' + esc(beforeFriendly) + '</div><img class="ac-cmp-img" src="' + esc(bUrl) + '" alt="' + esc(beforeFriendly) + '"/></div>' +
          '<div class="ac-diff-pane"><div class="ac-diff-pane-lbl" title="' + esc(afterFriendly) + '">' + esc(afterFriendly) + '</div><img class="ac-cmp-img" src="' + esc(aUrl) + '" alt="' + esc(afterFriendly) + '"/></div>' +
          '</div>';
      } else {
        stageInner =
          '<div class="ac-curtain-stage" id="ac-curtain-stage">' +
          '<img class="ac-curtain-img" src="' + esc(aUrl) + '" alt="' + esc(afterFriendly) + '"/>' +
          '<div class="ac-curtain-before" id="ac-curtain-before" style="clip-path:inset(0 ' + (100 - ac.compareSliderPct) + '% 0 0)">' +
          '<img class="ac-curtain-img" src="' + esc(bUrl) + '" alt="' + esc(beforeFriendly) + '"/>' +
          '</div>' +
          '<div class="ac-curtain-line" id="ac-curtain-line" style="left:' + ac.compareSliderPct + '%"><span class="ac-curtain-knob">' + AC_ICONS.splitHandle + '</span></div>' +
          '<span class="ac-corner-tag ac-tag-l">' + esc(beforeFriendly.split(' · ')[0]) + '</span><span class="ac-corner-tag ac-tag-r">' + esc(afterFriendly.split(' · ')[0]) + '</span>' +
          '</div>' +
          '<div class="ac-slider-bar"><span>' + esc(beforeFriendly.split(' · ')[0]) + '</span><input type="range" class="ac-slim-range" id="ac-curtain-range" min="0" max="100" value="' + ac.compareSliderPct + '"/><span>' + esc(afterFriendly.split(' · ')[0]) + '</span></div>';
      }

      imageStageHtml =
        '<section class="ac-section">' +
        '<div class="ac-section-head"><span class="ac-section-label">' + AC_ICONS.image + '<span>Interactive Image Comparison</span></span>' +
        '<div class="ac-seg-group">' +
        '<button type="button" class="ac-seg-btn' + (ac.compareView !== 'side' ? ' active' : '') + '" data-ac-cv="slider">Split Slider</button>' +
        '<button type="button" class="ac-seg-btn' + (ac.compareView === 'side' ? ' active' : '') + '" data-ac-cv="side">Side-by-Side</button>' +
        '</div></div>' + stageInner + '</section>';
    }

    // 3. Conservation & Integrity Metrics (Before -> After)
    var consHtml = consRows.length ? (
      '<section class="ac-section"><div class="ac-section-head"><span class="ac-section-label">' + AC_ICONS.shield + '<span>Conservation &amp; Integrity Metrics (Before → After)</span></span></div>' +
      '<div style="overflow-x:auto"><table class="ac-cmp-table"><thead><tr><th>Metric</th><th>' + esc(beforeFriendly.split(' · ')[0]) + '</th><th>' + esc(afterFriendly.split(' · ')[0]) + '</th><th>Delta</th><th>Status</th></tr></thead><tbody>' +
      consRows.map(function (r) {
        return '<tr><td><strong>' + esc(r.metric) + '</strong></td><td>' + esc(r.before) + '</td><td>' + esc(r.after) + '</td><td>' + esc(r.delta) + '</td><td>' + statusPill(r.status) + '</td></tr>';
      }).join('') +
      '</tbody></table></div></section>'
    ) : '';

    // 4. Document Pages (Original vs Latest — Changed Pages Only)
    var pagesHtml = renderChangedPagesSection(jawiPages, AC_ICONS.book, 'Jawi Manuscript Changes (Original vs Latest)', true) +
      renderChangedPagesSection(pagesInfo, AC_ICONS.fileText, 'Document Text Changes (Original vs Latest)', false);

    // 5. Intake Metadata Comparison (Before -> After)
    var visibleMeta = ac.compareMetaChangedOnly
      ? metaRows.filter(function (m) { return m.status !== 'Unchanged'; })
      : metaRows;
    var metaHtml = metaRows.length ? (
      '<section class="ac-section"><div class="ac-section-head"><span class="ac-section-label">' + AC_ICONS.clipboard + '<span>Intake Metadata Comparison (Before → After)</span></span>' +
      '<label class="ac-check-opt"><input type="checkbox" id="ac-meta-chg-only"' + (ac.compareMetaChangedOnly ? ' checked' : '') + '/> Changed fields only</label></div>' +
      '<div style="overflow-x:auto"><table class="ac-cmp-table"><thead><tr><th>Field</th><th>Before</th><th>After</th><th>Status</th></tr></thead><tbody>' +
      (visibleMeta.length ? visibleMeta.map(function (m) {
        return '<tr><td><strong>' + esc(m.label || m.field) + '</strong></td><td class="' + (m.status === 'Updated' || m.status === 'Removed' ? 'ac-cell-before' : '') + '">' + esc(m.before) + '</td><td class="' + (m.status === 'Updated' || m.status === 'Added' ? 'ac-cell-after' : '') + '">' + esc(m.after) + '</td><td>' + statusPill(m.status) + '</td></tr>';
      }).join('') : '<tr><td colspan="4" style="text-align:center;opacity:.7">No metadata fields changed.</td></tr>') +
      '</tbody></table></div></section>'
    ) : '';

    // 6. Format Migration Fidelity
    var fidelityHtml = fidelity ? (
      '<section class="ac-section"><div class="ac-section-head"><span class="ac-section-label">' + AC_ICONS.packageBox + '<span>Format Migration Fidelity</span></span>' + statusPill(fidelity.verdict || 'PASS') + '</div>' +
      '<div class="ac-fid-grid">' +
      '<div class="ac-fid-cell"><span>Format</span><strong>' + esc(fidelity.source_format) + ' → ' + esc(fidelity.target_format) + '</strong></div>' +
      '<div class="ac-fid-cell"><span>File Size</span><strong>' + esc(fidelity.before_size_human) + ' → ' + esc(fidelity.after_size_human) + '</strong></div>' +
      '<div class="ac-fid-cell"><span>Dimensions</span><strong>' + esc(fidelity.before_dimensions) + ' → ' + esc(fidelity.after_dimensions) + ' ' + statusPill(fidelity.dimensions_status) + '</strong></div>' +
      '<div class="ac-fid-cell"><span>Visual Fidelity (aHash)</span><strong>' + (fidelity.visual_similarity_pct != null ? fidelity.visual_similarity_pct + '% · ' : '') + statusPill(fidelity.visual_status) + '</strong></div>' +
      '<div class="ac-fid-cell"><span>Metadata / EXIF Retention</span><strong>' + statusPill(fidelity.metadata_retention) + '</strong></div>' +
      '<div class="ac-fid-cell"><span>SHA-256 Checksums</span><strong style="font-family:var(--ac-font-mono);font-size:.72rem">' + esc((fidelity.before_sha256 || '—').slice(0, 12)) + ' → ' + esc((fidelity.after_sha256 || '—').slice(0, 12)) + '</strong></div>' +
      '</div></section>'
    ) : '';

    body.innerHTML = docSectionHtml + uploadSectionHtml + imageStageHtml + consHtml + pagesHtml + metaHtml + fidelityHtml;
    footer.innerHTML =
      '<span class="ac-footer-note">Local archival analysis · 0 LLM tokens</span>' +
      '<button type="button" class="ac-btn ac-btn-primary" id="ac-cmp-run-btn" disabled>Compare Uploaded Files</button>';

    function syncCompareSubmitState() {
      var btn = document.getElementById('ac-cmp-run-btn');
      if (!btn) return;
      var sel = document.getElementById('ac-cmp-doc-sel');
      var hasFiles = !!(ac.cmpBeforeFile && ac.cmpAfterFile);
      var hasDoc = !!(ac.isAdmin && sel && String(sel.value || '').trim());
      btn.disabled = !(hasFiles || hasDoc);
    }

    // Bind custom dropzones (click + drag-and-drop)
    function bindDropCard(cardId, inputId, lblId, slotKey) {
      var card = document.getElementById(cardId);
      var input = document.getElementById(inputId);
      var lbl = document.getElementById(lblId);
      if (!card || !input) return;
      function applyFile(f) {
        if (!f) return;
        ac[slotKey] = f;
        card.classList.add('ac-selected');
        if (lbl) lbl.textContent = f.name;
        syncCompareSubmitState();
      }
      input.addEventListener('change', function () {
        if (input.files && input.files[0]) applyFile(input.files[0]);
      });
      card.addEventListener('dragover', function (e) {
        e.preventDefault();
        card.classList.add('ac-dragover');
      });
      card.addEventListener('dragleave', function () {
        card.classList.remove('ac-dragover');
      });
      card.addEventListener('drop', function (e) {
        e.preventDefault();
        card.classList.remove('ac-dragover');
        var f = e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0];
        if (f) applyFile(f);
      });
    }
    bindDropCard('ac-drop-before', 'ac-cmp-before-in', 'ac-drop-before-lbl', 'cmpBeforeFile');
    bindDropCard('ac-drop-after', 'ac-cmp-after-in', 'ac-drop-after-lbl', 'cmpAfterFile');

    async function runDocumentComparison(triggerBtn, idleLabel) {
      var sel = document.getElementById('ac-cmp-doc-sel');
      var slug = sel && sel.value;
      if (!slug) { acToast('Select an archived document first.', false); return; }
      if (triggerBtn) { triggerBtn.disabled = true; triggerBtn.textContent = 'Comparing…'; }
      var r = await acApi('/canvas/api/compare-document/' + encodeURIComponent(slug));
      if (triggerBtn) { triggerBtn.disabled = false; triggerBtn.textContent = idleLabel; }
      if (r.ok && r.data) {
        r.data.documents = docs;
        ac.data = r.data;
        renderCompareCanvas(body, footer);
      } else {
        acToast((r.data && r.data.reason) || 'Comparison failed', false);
      }
    }

    // Bind Compare Document button
    var docBtn = document.getElementById('ac-cmp-doc-btn');
    if (docBtn) {
      docBtn.onclick = function () { runDocumentComparison(docBtn, 'Compare Original vs Latest'); };
    }
    var docSelEl = document.getElementById('ac-cmp-doc-sel');
    if (docSelEl) {
      docSelEl.addEventListener('change', syncCompareSubmitState);
    }
    syncCompareSubmitState();

    // Bind Sticky Footer Primary CTA (Compare Two Uploaded Files; falls back to selected document if no files chosen)
    var runBtn = document.getElementById('ac-cmp-run-btn');
    if (runBtn) {
      runBtn.onclick = async function () {
        var bIn = document.getElementById('ac-cmp-before-in');
        var aIn = document.getElementById('ac-cmp-after-in');
        var bf = ac.cmpBeforeFile || (bIn && bIn.files && bIn.files[0]);
        var af = ac.cmpAfterFile || (aIn && aIn.files && aIn.files[0]);
        if (!bf && !af) {
          var sel = document.getElementById('ac-cmp-doc-sel');
          if (sel && sel.value) {
            await runDocumentComparison(runBtn, 'Compare Uploaded Files');
            return;
          }
          acToast('Choose both a Before file and an After file, or select an archived document.', false);
          return;
        }
        if (!bf || !af) { acToast('Choose both a Before file and an After file.', false); return; }
        runBtn.disabled = true;
        runBtn.textContent = 'Analyzing…';
        var fd = new FormData();
        fd.append('before_file', bf);
        fd.append('after_file', af);
        var r = await acApi('/canvas/api/compare-analyze', { method: 'POST', body: fd });
        runBtn.disabled = false;
        runBtn.textContent = 'Compare Uploaded Files';
        if (r.ok && r.data) {
          r.data.documents = docs;
          ac.data = r.data;
          renderCompareCanvas(body, footer);
          acToast('Before → After analysis complete.', true);
        } else {
          acToast((r.data && r.data.reason) || 'Comparison failed', false);
        }
      };
    }

    // View mode switches (Split Slider | Side-by-Side) & Diff mode switches (Side-by-Side Diff | Unified Diff)
    body.querySelectorAll('[data-ac-cv]').forEach(function (b) {
      b.onclick = function () {
        ac.compareView = b.getAttribute('data-ac-cv');
        renderCompareCanvas(body, footer);
      };
    });
    body.querySelectorAll('[data-ac-cdm]').forEach(function (b) {
      b.onclick = function () {
        ac.compareDiffMode = b.getAttribute('data-ac-cdm');
        renderCompareCanvas(body, footer);
      };
    });

    // Interactive Curtain Slider
    var cRange = document.getElementById('ac-curtain-range');
    var cBefore = document.getElementById('ac-curtain-before');
    var cLine = document.getElementById('ac-curtain-line');
    var cStage = document.getElementById('ac-curtain-stage');
    function setCurtain(pct) {
      ac.compareSliderPct = Math.max(0, Math.min(100, Math.round(pct)));
      if (cRange) cRange.value = String(ac.compareSliderPct);
      if (cBefore) cBefore.style.clipPath = 'inset(0 ' + (100 - ac.compareSliderPct) + '% 0 0)';
      if (cLine) cLine.style.left = ac.compareSliderPct + '%';
    }
    if (cRange) cRange.oninput = function (e) { setCurtain(Number(e.target.value)); };
    if (cStage) {
      var dragging = false;
      var updateFromEvent = function (e) {
        var rect = cStage.getBoundingClientRect();
        if (rect.width > 0) setCurtain(((e.clientX - rect.left) / rect.width) * 100);
      };
      cStage.addEventListener('mousedown', function (e) { dragging = true; updateFromEvent(e); });
      window.addEventListener('mousemove', function (e) { if (dragging) updateFromEvent(e); });
      window.addEventListener('mouseup', function () { dragging = false; });
    }

    // Overlay Blend Slider
    var bRange = document.getElementById('ac-blend-range');
    var bTop = document.getElementById('ac-blend-top');
    if (bRange && bTop) {
      bRange.oninput = function (e) {
        ac.compareBlendPct = Number(e.target.value);
        bTop.style.opacity = String(ac.compareBlendPct / 100);
      };
    }

    // Metadata Changed-only Toggle
    var mChk = document.getElementById('ac-meta-chg-only');
    if (mChk) {
      mChk.onchange = function () {
        ac.compareMetaChangedOnly = mChk.checked;
        renderCompareCanvas(body, footer);
      };
    }
  }

  function upgradeCanvasLinks() {
    var links = document.querySelectorAll('a[href*="#arkib-canvas:"]:not([data-ac-card="1"])');
    links.forEach(function (a) {
      var parsed = parseCanvasHash(a.getAttribute('href') || '');
      if (!parsed) return;
      a.setAttribute('data-ac-card', '1');
      var isOcr = parsed.mode === 'ocr';
      var isCmp = parsed.mode === 'compare';
      var title = isCmp ? 'Before & After Comparison Studio' : isOcr ? 'Jawi OCR Workbench' : 'Identity Enrollment Canvas';
      var sub = isCmp
        ? 'Interactive slider · Changed pages · Conservation & Migration Fidelity'
        : isOcr
          ? 'Edit Jawi & Rumi side-by-side · Export DOCX / PDF'
          : 'Crop photo, set group folder & enroll to archive';
      var iconSvg = isCmp
        ? acSvg('<rect x="3" y="4" width="18" height="16" rx="2"/><line x1="12" y1="4" x2="12" y2="20"/>', 16)
        : isOcr
          ? acSvg('<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="16" y1="13" x2="8" y2="13"/><line x1="16" y1="17" x2="8" y2="17"/>', 16)
          : acSvg('<path d="M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2"/><circle cx="12" cy="7" r="4"/>', 16);
      a.innerHTML =
        '<span class="ac-cc-left">' +
        '  <span class="ac-cc-icon">' + iconSvg + '</span>' +
        '  <span class="ac-cc-meta">' +
        '    <span class="ac-cc-title">' + title + '</span>' +
        '    <span class="ac-cc-sub">' + sub + '</span>' +
        '  </span>' +
        '</span>' +
        '<span class="ac-cc-open"><span>Open</span>' + AC_ICONS.arrowUpRight + '</span>';

      // Guarantee the pure Jawi <-> Rumi (DBP) table is ALWAYS displayed in chat even if the LLM omitted it
      if (isOcr && parsed.id && !a.getAttribute('data-jawi-tbl-injected')) {
        a.setAttribute('data-jawi-tbl-injected', '1');
        var replyBox = a.closest('.arkib-reply-box, .markdown, [data-testid*="message"]') || a.parentElement;
        var alreadyHasJawi = replyBox && /[\u0600-\u06FF]/.test(replyBox.innerText || '');
        if (!alreadyHasJawi) {
          fetch(API_BASE + '/canvas/api/session/ocr?id=' + encodeURIComponent(parsed.id), { credentials: 'include' })
            .then(function (resp) { return resp.ok ? resp.json() : null; })
            .then(function (data) {
              if (!data || !Array.isArray(data.corrected_jawi_lines) || !data.corrected_jawi_lines.length) return;
              if (replyBox && replyBox.querySelector('.arkib-chat-jawi-tbl')) return;
              var jLines = data.corrected_jawi_lines.map(function (s) {
                return String(s || '').replace(/[\u064B-\u065F\u0670\u06D6-\u06ED]/g, '').trim();
              }).filter(Boolean);
              var rLines = Array.isArray(data.standard_malay_rumi_lines) ? data.standard_malay_rumi_lines : [];
              if (!jLines.length) return;
              var rowsHtml = jLines.map(function (jl, idx) {
                var rl = String(rLines[idx] || '').trim();
                var cap = rl ? rl.charAt(0).toUpperCase() + rl.slice(1) : '';
                return '<tr><td dir="rtl" style="padding:7px 12px;border-bottom:1px solid var(--sh-border,rgba(148,163,184,0.18));font-size:17px;font-family:\'Amiri\',\'Scheherazade New\',\'Traditional Arabic\',serif;text-align:right">' +
                  esc(jl) + '</td><td style="padding:7px 12px;border-bottom:1px solid var(--sh-border,rgba(148,163,184,0.18));font-size:13.5px">' +
                  esc(cap) + '</td></tr>';
              }).join('');
              var tblWrap = document.createElement('div');
              tblWrap.className = 'arkib-chat-jawi-tbl';
              tblWrap.style.cssText = 'margin:8px 0 10px 0;border:1px solid var(--sh-border,rgba(148,163,184,0.22));border-radius:10px;overflow:hidden;background:rgba(15,23,42,0.35)';
              tblWrap.innerHTML =
                '<table style="width:100%;border-collapse:collapse">' +
                '<thead><tr style="background:rgba(148,163,184,0.08)">' +
                '<th style="padding:7px 12px;text-align:right;font-size:12px;font-weight:600;border-bottom:1px solid var(--sh-border,rgba(148,163,184,0.22))">Teks Jawi</th>' +
                '<th style="padding:7px 12px;text-align:left;font-size:12px;font-weight:600;border-bottom:1px solid var(--sh-border,rgba(148,163,184,0.22))">Rumi (DBP)</th>' +
                '</tr></thead><tbody>' + rowsHtml + '</tbody></table>';
              var anchorParent = a.parentNode;
              if (anchorParent) anchorParent.insertBefore(tblWrap, a);
            })
            .catch(function () {});
        }
      }
    });
  }

  var acObserver = new MutationObserver(function () {
    mountCanvasButton();
    upgradeCanvasLinks();
  });
  acObserver.observe(document.documentElement, { childList: true, subtree: true });
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', function () { mountCanvasButton(); upgradeCanvasLinks(); });
  } else {
    mountCanvasButton();
    upgradeCanvasLinks();
  }

  // Passive chatbot prompt tracker for User Insights & Hot Topics (never blocks or alters chat)
  var _lastTrackedPrompt = '';
  var _lastTrackedAt = 0;
  function sendChatPromptAnalytics(rawText) {
    var txt = String(rawText || '').trim();
    var now = Date.now();
    if (txt.length < 2) return;
    if (txt === _lastTrackedPrompt && (now - _lastTrackedAt) < 4000) return;
    _lastTrackedPrompt = txt;
    _lastTrackedAt = now;
    try {
      fetch(API_ORIGIN + '/canvas/api/track-chat-query', {
        method: 'POST',
        credentials: 'include',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ prompt: txt.slice(0, 280) })
      }).catch(function () {});
    } catch (_) {}
  }
  document.addEventListener('keydown', function (ev) {
    if (ev.key === 'Enter' && !ev.shiftKey && !ev.isComposing) {
      var t = ev.target;
      if (t && (t.id === 'prompt-textarea' || (t.tagName === 'TEXTAREA' && t.closest && t.closest('form')))) {
        if (!t.closest('#rf-admin-stage') && !t.closest('#ac-drawer')) {
          sendChatPromptAnalytics(t.value || t.textContent || '');
        }
      }
    }
  }, true);
  document.addEventListener('click', function (ev) {
    var btn = ev.target && ev.target.closest && ev.target.closest('button[data-testid="send-button"], button[type="submit"]');
    if (!btn || btn.closest('#rf-admin-stage') || btn.closest('#ac-drawer')) return;
    var form = btn.closest('form');
    if (!form) return;
    var ta = form.querySelector('#prompt-textarea, textarea');
    if (ta) sendChatPromptAnalytics(ta.value || ta.textContent || '');
  }, true);

  // Do NOT auto-reopen stale session text on a fresh /c/new page reload; clear stale hash if on /c/new
  var initParsed = parseCanvasHash(window.location.hash || '');
  if (initParsed) {
    if (window.location.pathname === '/c/new' || window.location.pathname === '/') {
      try { history.replaceState(null, '', window.location.pathname + window.location.search); } catch (_) {}
    } else {
      setTimeout(function () { openCanvas(initParsed.mode, initParsed.id, true); }, 450);
    }
  }
})();

// ─── LibreChat Chat Pipeline Flow, Breadcrumbs, Humanizer & A2UI Surfaces ────
(function () {
  if (window.__arkibPipelineFlowInit) return;
  window.__arkibPipelineFlowInit = true;

  var SPARK_SVG = '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3l2.2 6.8L21 12l-6.8 2.2L12 21l-2.2-6.8L3 12l6.8-2.2L12 3z"/></svg>';
  var CHEV_SVG = '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>';
  var CRUMB_SEP_SVG = '<svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="9 18 15 12 9 6"/></svg>';
  var CHECK_SM_SVG = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="20 6 9 17 4 12"/></svg>';
  var BOLT_SVG = '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/></svg>';
  var FILE_SM_SVG = '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="16" y1="13" x2="8" y2="13"/><line x1="16" y1="17" x2="8" y2="17"/></svg>';
  var EYE_SM_SVG = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"/><circle cx="12" cy="12" r="3"/></svg>';
  var DL_SM_SVG = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/></svg>';

  function escHtml(s) {
    return String(s || '').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
  }

  var PIPELINES = {
    arkib_translate_dbp: {
      breadcrumb: ['Arkib', 'Terjemahan DBP', 'ms-MY'],
      steps: [
        'Mengunci istilah glosari rasmi DBP & arkib',
        'Menjalankan terjemahan Bahasa Melayu Malaysia (ms-MY)',
        'Menyaring kebocoran istilah Indonesia (Lexicon / FastText)',
        'Mengesahkan ketepatan ejaan rasmi DBP'
      ],
      done: 'Terjemahan Bahasa Melayu (DBP) siap',
      failed: 'Tidak dapat melengkapkan terjemahan DBP'
    },
    arkib_choose_image_action: {
      breadcrumb: ['Arkib', 'Gambar Dimuat Naik', 'Pilih Tindakan'],
      steps: [
        'Menerima gambar yang dimuat naik',
        'Menyediakan pilihan tindakan arkib untuk anda'
      ],
      done: 'Sedia — sila pilih tindakan di bawah',
      failed: 'Tidak dapat menyediakan pilihan tindakan'
    },
    arkib_identify_faces: {
      breadcrumb: ['Archive', 'Biometrics', 'Identity Verification'],
      steps: [
        'Loading uploaded image',
        'Detecting faces and facial landmarks',
        'Extracting biometric face embeddings',
        'Matching against enrolled archive identities'
      ],
      done: 'Identity recognition complete',
      failed: 'Unable to complete identity recognition'
    },
    arkib_detect_faces: {
      breadcrumb: ['Archive', 'Biometrics', 'Face Detection'],
      steps: [
        'Loading uploaded image',
        'Scanning image for human faces',
        'Locating face boundaries and alignment points'
      ],
      done: 'Face detection complete',
      failed: 'Unable to detect faces in image'
    },
    arkib_search_identity: {
      breadcrumb: ['Archive', 'People Directory', 'Profile Lookup'],
      steps: [
        'Understanding identity search request',
        'Searching enrolled archive profiles',
        'Retrieving public profile details and reference photos'
      ],
      done: 'Identity profile retrieved',
      failed: 'Unable to retrieve identity profile'
    },
    arkib_list_identities: {
      breadcrumb: ['Archive', 'People Directory', 'Enrolled List'],
      steps: [
        'Connecting to archive identity directory',
        'Loading enrolled people and group folders',
        'Compiling profile summaries and photo counts'
      ],
      done: 'Enrolled identity directory ready',
      failed: 'Unable to load identity directory'
    },
    arkib_analyze_image: {
      breadcrumb: ['Archive', 'Visual Analysis', 'Scene & Context'],
      steps: [
        'Loading uploaded archival image',
        'Inspecting visual content, people, and landmarks',
        'Cross-checking against archive visual records'
      ],
      done: 'Visual image analysis complete',
      failed: 'Unable to analyze uploaded image'
    },
    arkib_decode_jawi: {
      breadcrumb: ['Archive', 'Manuscripts & OCR', 'Jawi Transliteration'],
      steps: [
        'Reading original Jawi script text',
        'Normalizing Arabic and Jawi letterforms (repairing dropped titik)',
        'Matching terms against Dewan Bahasa dan Pustaka lexicon',
        'Transliterating Jawi into Standard Bahasa Malaysia (Rumi)',
        'Filtering leaking Indonesian terms (Lexicon / FastText)',
        'Confirming official Dewan Bahasa dan Pustaka (DBP) spelling accuracy',
        'Converting Hijri colophon dates to Masihi calendar'
      ],
      done: 'Jawi transcription and DBP-verified Rumi ready',
      failed: 'Unable to decode Jawi text'
    },
    arkib_ocr_document: {
      breadcrumb: ['Archive', 'Manuscripts & OCR', 'Document Transcription'],
      steps: [
        'Inspecting uploaded document scan & layout regions',
        'Routing script modality (Printed Rumi / Printed Jawi / Handwritten)',
        'Extracting original text with titik-safe binarization',
        'Filtering leaking Indonesian terms & confirming official DBP spelling',
        'Identifying key dates, names, and archival topics'
      ],
      done: 'Document transcription and DBP-verified metadata ready',
      failed: 'Unable to read uploaded document'
    },
    arkib_search_documents: {
      breadcrumb: ['Archive', 'Documents', 'Catalog Search'],
      steps: [
        'Parsing archival document search criteria',
        'Searching digitized manuscripts, records, and transcriptions',
        'Ranking matching records by relevance and era'
      ],
      done: 'Matching archival documents retrieved',
      failed: 'Unable to search archival documents'
    },
    arkib_summarize_document: {
      breadcrumb: ['Archive', 'Documents', 'Executive Summary'],
      steps: [
        'Reading archived document transcription',
        'Extracting main themes, key names, and historical dates',
        'Drafting concise archival summary'
      ],
      done: 'Archival document summary ready',
      failed: 'Unable to summarize document'
    },
    arkib_search_locations: {
      breadcrumb: ['Archive', 'Locations', 'Heritage Lookup'],
      steps: [
        'Parsing location and landmark query',
        'Searching archival halls, buildings, and heritage sites',
        'Retrieving location descriptions and reference photos'
      ],
      done: 'Archival location details retrieved',
      failed: 'Unable to retrieve location records'
    },
    arkib_enhance_image: {
      breadcrumb: ['Archive', 'Image Restoration', 'Enhancement & Upscaling'],
      steps: [
        'Inspecting original scan resolution and clarity',
        'Reducing noise, yellowing, and fading artifacts',
        'Enhancing archival ink contrast and image sharpness',
        'Measuring before and after readability improvement'
      ],
      done: 'Enhanced archival image ready',
      failed: 'Unable to enhance archival image'
    },
    arkib_assess_conservation: {
      breadcrumb: ['Archive', 'Conservation', 'Condition Assessment'],
      steps: [
        'Inspecting archival scan illumination and paper surface',
        'Detecting fading, stains, tears, and aging signs',
        'Scoring physical condition and preservation priority',
        'Preparing recommended conservation actions'
      ],
      done: 'Conservation condition assessment complete',
      failed: 'Unable to complete conservation assessment'
    },
    arkib_detect_authenticity: {
      breadcrumb: ['Archive', 'Forensics', 'Authenticity Check'],
      steps: [
        'Inspecting image metadata and encoding structure',
        'Analyzing compression consistency and noise patterns',
        'Evaluating tampering and authenticity indicators'
      ],
      done: 'Authenticity inspection complete',
      failed: 'Unable to complete authenticity check'
    },
    arkib_compare_before_after: {
      breadcrumb: ['Archive', 'Preservation', 'Before & After Diff'],
      steps: [
        'Loading original and updated archival versions',
        'Comparing file checksums and visual similarity',
        'Detecting text, metadata, and visual differences'
      ],
      done: 'Before and after comparison ready',
      failed: 'Unable to compare archival versions'
    },
    arkib_request_enrollment: {
      breadcrumb: ['Archive', 'Governance', 'Enrollment Submission'],
      steps: [
        'Validating submitted identity details and face photo',
        'Checking for duplicate or conflicting archive profiles',
        'Staging enrollment request for administrator approval'
      ],
      done: 'Enrollment request submitted for review',
      failed: 'Unable to submit enrollment request'
    },
    arkib_request_update_metadata: {
      breadcrumb: ['Archive', 'Governance', 'Metadata Update'],
      steps: [
        'Validating proposed profile metadata updates',
        'Recording requested changes in approval queue'
      ],
      done: 'Metadata update request submitted for review',
      failed: 'Unable to submit metadata update'
    },
    arkib_enroll_named_identity: {
      breadcrumb: ['Archive', 'Biometrics', 'Direct Enrollment'],
      steps: [
        'Validating face photo and identity details',
        'Extracting facial biometric vectors',
        'Saving profile and reference photo to archive'
      ],
      done: 'Identity enrolled into archive',
      failed: 'Unable to enroll identity'
    },
    arkib_enroll_or_learn: {
      breadcrumb: ['Archive', 'Biometrics', 'Profile Training'],
      steps: [
        'Validating face photo and identity details',
        'Extracting facial biometric vectors',
        'Updating archive identity database'
      ],
      done: 'Archive biometric profile updated',
      failed: 'Unable to update biometric profile'
    },
    arkib_rename_identity: {
      breadcrumb: ['Archive', 'People Directory', 'Rename Record'],
      steps: [
        'Locating enrolled identity record',
        'Updating identity name across profiles and folders',
        'Recording audit revision entry'
      ],
      done: 'Identity renamed successfully',
      failed: 'Unable to rename identity'
    },
    arkib_delete_identity: {
      breadcrumb: ['Archive', 'People Directory', 'Remove Record'],
      steps: [
        'Locating enrolled identity record',
        'Removing profile vectors and recording audit revision'
      ],
      done: 'Identity removed from archive',
      failed: 'Unable to remove identity'
    },
    arkib_list_pending_requests: {
      breadcrumb: ['Archive', 'Governance', 'Approval Queue'],
      steps: [
        'Checking governance approval queue',
        'Loading pending enrollment and metadata requests'
      ],
      done: 'Pending approval queue retrieved',
      failed: 'Unable to load pending requests'
    },
    arkib_review_pending_request: {
      breadcrumb: ['Archive', 'Governance', 'Review Decision'],
      steps: [
        'Loading staged submission details',
        'Applying administrator review decision',
        'Updating archive index and audit log'
      ],
      done: 'Review decision recorded',
      failed: 'Unable to process review decision'
    },
    arkib_system_health: {
      breadcrumb: ['Archive', 'System', 'Health Telemetry'],
      steps: [
        'Checking local archive services and vision models',
        'Measuring memory, disk capacity, and response speed',
        'Evaluating overall system health status'
      ],
      done: 'System health report ready',
      failed: 'Unable to retrieve system health'
    },
    arkib_verify_integrity: {
      breadcrumb: ['Archive', 'System', 'Integrity Check'],
      steps: [
        'Scanning registered archival files and checksums',
        'Verifying file hashes against stored baseline',
        'Checking for missing or externally modified records'
      ],
      done: 'Archive integrity verification complete',
      failed: 'Unable to verify archive integrity'
    }
  };

  // ─── Internal Variable / Constant → Human-Readable Dictionary ─────────────
  var HUMAN_TOKEN_MAP = {
    face_restore: 'Portrait Face Restoration (CodeFormer)',
    portrait_restore: 'Portrait Face Restoration (CodeFormer)',
    jawi_manuscript: 'Jawi Manuscript Enhancement (5-Step)',
    ai_upscale_4x: 'AI Super-Resolution (4×)',
    ai_upscale_2x: 'AI Super-Resolution (2×)',
    ai_upscale_anime: 'AI Illustration Upscale (4×)',
    upscale_4x: 'AI Super-Resolution (4×)',
    upscale_2x: 'AI Super-Resolution (2×)',
    deyellow_restore: 'De-Yellow & Color Restoration',
    denoise_sharpen: 'Denoise & Sharpen',
    jawi_ink_contrast: 'Jawi Ink Contrast Boost',
    ocr_clean: 'OCR Document Cleanup',
    auto_archival_restore: 'Auto Archival Restoration',
    sharpness_index: 'Sharpness',
    dynamic_range: 'Dynamic Range',
    quality_score: 'Image Quality',
    readability_score: 'Readability',
    contrast_score: 'Contrast',
    blur_score: 'Blur Level',
    noise_level: 'Noise Level',
    fraud_risk: 'Authenticity Risk',
    authenticity_score: 'Authenticity Score',
    damage_level: 'Damage Severity',
    conservation_priority: 'Conservation Priority',
    NOT_IN_DATABASE: 'Not Found in Archive',
    NO_FACE_DETECTED: 'No Face Detected',
    VERIFIED_INTACT: 'Verified Intact',
    CRITICAL_OVERLOAD: 'Critical System Load',
    HUMAN_VERIFIED: 'Human Verified',
    PENDING_APPROVAL: 'Pending Approval',
    ARCHIVAL_HIGH: 'Archival High',
    ARCHIVAL_STANDARD: 'Archival Standard',
    WEB_MEDIUM: 'Standard Resolution',
    LOW_RES: 'Low Resolution',
    LOW_READABILITY: 'Low Readability',
    MODERATE_READABILITY: 'Moderate Readability',
    HIGH_READABILITY: 'High Readability',
    EXCELLENT_READABILITY: 'Excellent Readability'
  };

  var TOKEN_KEYS_REGEX = new RegExp(
    '\\b(' + Object.keys(HUMAN_TOKEN_MAP).join('|') + '|(?:arkib|rojakface)_[a-z0-9_]+)\\b',
    'g'
  );

  function humanizeToolLabel(rawName) {
    var clean = String(rawName || '')
      .replace(/^(arkib|rojakface|mcp)_+/i, '')
      .replace(/[_\-]+/g, ' ')
      .trim();
    if (!clean) return 'Archive task';
    var acronyms = { ocr: 'OCR', pdf: 'PDF', docx: 'DOCX', sql: 'SQL', ai: 'AI', id: 'ID', api: 'API', jawi: 'Jawi', rumi: 'Rumi', url: 'URL' };
    return clean.split(/\s+/).map(function (w, idx) {
      var lc = w.toLowerCase();
      if (acronyms[lc]) return acronyms[lc];
      return idx === 0 ? (lc.charAt(0).toUpperCase() + lc.slice(1)) : lc;
    }).join(' ');
  }

  function matchCaseWord(src, replacement) {
    if (!src) return replacement;
    if (src === src.toUpperCase()) return replacement.toUpperCase();
    if (src.charAt(0) === src.charAt(0).toUpperCase()) {
      return replacement.charAt(0).toUpperCase() + replacement.slice(1);
    }
    return replacement;
  }

  function replaceInternalTokens(rawText) {
    if (!rawText) return rawText;
    return String(rawText)
      .replace(TOKEN_KEYS_REGEX, function (match) {
        if (HUMAN_TOKEN_MAP[match]) return HUMAN_TOKEN_MAP[match];
        var lc = match.toLowerCase();
        if (HUMAN_TOKEN_MAP[lc]) return HUMAN_TOKEN_MAP[lc];
        if (/^(arkib|rojakface)_/i.test(match)) return humanizeToolLabel(match);
        return match;
      })
      .replace(/\bMean Luminance\b/g, 'Brightness')
      .replace(/\bContrast StdDev\b/g, 'Contrast')
      .replace(/\bSharpness Index\b/g, 'Sharpness')
      .replace(/\b(arsip)\b/gi, function (m) { return matchCaseWord(m, 'arkib'); })
      .replace(/\b(konservasi)\b/gi, function (m) { return matchCaseWord(m, 'pemuliharaan'); })
      .replace(/\b(seputar)\b/gi, function (m) { return matchCaseWord(m, 'berkaitan'); })
      .replace(/\b(setelah)\b/gi, function (m) { return matchCaseWord(m, 'selepas'); })
      .replace(/\((FAIR|GOOD|POOR|EXCELLENT|MODERATE)\)/g, function (_, w) {
        return '(' + w.charAt(0) + w.slice(1).toLowerCase() + ')';
      })
      .replace(/(,\s*)(FAIR|GOOD|POOR|EXCELLENT|MODERATE)\b/g, function (_, sep, w) {
        return sep + w.charAt(0) + w.slice(1).toLowerCase();
      });
  }

  // ─── Self-Calibrating Estimated Reply Duration Engine ─────────────────────
  var ETA_STORAGE_KEY = 'arkib_reply_eta_v1';
  var CLOCK_SM_SVG = '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/></svg>';

  var ETA_DEFAULTS = {
    arkib_translate_dbp: { min: 3, max: 10, label: 'Menterjemah teks ke Bahasa Melayu (DBP)…' },
    arkib_choose_image_action: { min: 1, max: 4, label: 'Menyediakan pilihan tindakan gambar…' },
    arkib_search_identity: { min: 2, max: 6, label: 'Retrieving identity profile…' },
    arkib_list_identities: { min: 2, max: 5, label: 'Loading identity directory…' },
    arkib_search_documents: { min: 2, max: 6, label: 'Searching archival documents…' },
    arkib_search_locations: { min: 2, max: 5, label: 'Searching archival locations…' },
    arkib_list_pending_requests: { min: 2, max: 5, label: 'Loading approval queue…' },
    arkib_system_health: { min: 2, max: 5, label: 'Checking system health…' },
    arkib_decode_jawi: { min: 3, max: 8, label: 'Decoding Jawi script…' },
    arkib_identify_faces: { min: 4, max: 10, label: 'Verifying face identity…' },
    arkib_detect_faces: { min: 4, max: 9, label: 'Detecting faces…' },
    arkib_verify_integrity: { min: 4, max: 10, label: 'Verifying archive checksums…' },
    arkib_compare_before_after: { min: 5, max: 12, label: 'Comparing before and after…' },
    arkib_analyze_image: { min: 7, max: 16, label: 'Analyzing archival image…' },
    arkib_ocr_document: { min: 8, max: 18, label: 'Transcribing document scan…' },
    arkib_assess_conservation: { min: 7, max: 16, label: 'Assessing image condition…' },
    arkib_detect_authenticity: { min: 6, max: 14, label: 'Checking image authenticity…' },
    arkib_summarize_document: { min: 6, max: 14, label: 'Drafting archival summary…' },
    arkib_enhance_image: { min: 10, max: 24, label: 'Enhancing & restoring image…' },
    __chat_image__: { min: 7, max: 16, label: 'Analyzing uploaded image…' },
    __chat_text__: { min: 3, max: 8, label: 'Drafting archival reply…' }
  };

  function loadEtaStats() {
    try {
      var raw = localStorage.getItem(ETA_STORAGE_KEY);
      var obj = raw ? JSON.parse(raw) : {};
      return (obj && typeof obj === 'object') ? obj : {};
    } catch (_) { return {}; }
  }

  function recordObservedDuration(key, secs) {
    if (!key || !Number.isFinite(secs) || secs < 0.3 || secs > 180) return;
    try {
      var stats = loadEtaStats();
      var prev = stats[key];
      var avg = prev && Number.isFinite(prev.avg) ? (prev.avg * 0.65 + secs * 0.35) : secs;
      stats[key] = { avg: Math.round(avg * 10) / 10, n: (prev && prev.n ? prev.n : 0) + 1 };
      localStorage.setItem(ETA_STORAGE_KEY, JSON.stringify(stats));
    } catch (_) {}
  }

  function getEstimatedInfo(key) {
    var base = ETA_DEFAULTS[key] || ETA_DEFAULTS.__chat_text__;
    var stats = loadEtaStats();
    var learned = stats[key];
    if (learned && Number.isFinite(learned.avg) && learned.n >= 1) {
      var lo = Math.max(1, Math.floor(learned.avg * 0.75));
      var hi = Math.max(lo + 2, Math.ceil(learned.avg * 1.3));
      return { min: lo, max: hi, label: base.label };
    }
    return base;
  }

  function formatEtaRange(info) {
    if (!info) return 'Est. ~3–8s';
    if (info.min === info.max) return 'Est. ~' + info.max + 's';
    return 'Est. ~' + info.min + '–' + info.max + 's';
  }

  function calcEtaProgress(elapsedSec, maxSec) {
    var m = Math.max(2, Number(maxSec || 8));
    if (elapsedSec <= m) {
      return Math.max(6, Math.min(88, Math.round((elapsedSec / m) * 84)));
    }
    var extra = elapsedSec - m;
    return Math.min(95, 88 + Math.round((1 - Math.exp(-extra / m)) * 7));
  }

  function inferEtaKeyFromPrompt(promptText, hasAttachment) {
    var t = String(promptText || '').toLowerCase();
    if (/\b(upscale|enhance|restore|de-?yellow|sharpen|denoise|perbaiki|jelaskan gambar|tingkatkan kualiti)\b/.test(t)) return 'arkib_enhance_image';
    if (/\b(jawi|rumi|transliterat|manuskrip)\b/.test(t) || /[\u0600-\u06FF]/.test(t)) return 'arkib_decode_jawi';
    if (/\b(ocr|transcrib|baca dokumen|extract text)\b/.test(t)) return 'arkib_ocr_document';
    if (/\b(authenticity|authentic|fake|tamper|forgery|tul[ei]n|manipulasi)\b/.test(t)) return 'arkib_detect_authenticity';
    if (/\b(conservation|damage|condition|kerosakan|pemuliharaan)\b/.test(t)) return 'arkib_assess_conservation';
    if (/\b(who is|siapa|identify|face|wajah)\b/.test(t)) return hasAttachment ? 'arkib_identify_faces' : 'arkib_search_identity';
    if (/\b(summarize|summary|ringkas|rumus)\b/.test(t)) return 'arkib_summarize_document';
    if (/\b(health|integrity|checksum|status sistem)\b/.test(t)) return 'arkib_system_health';
    return hasAttachment ? '__chat_image__' : '__chat_text__';
  }

  function getPipelineForTool(toolKey) {
    if (PIPELINES[toolKey]) return PIPELINES[toolKey];
    var label = humanizeToolLabel(toolKey);
    return {
      breadcrumb: ['Archive', 'Workflow', label],
      steps: [
        'Preparing request for ' + label.toLowerCase(),
        'Processing archive records and context',
        'Verifying results for response'
      ],
      done: label + ' complete',
      failed: 'Unable to complete ' + label.toLowerCase()
    };
  }

  var KNOWN_PIPELINE_KEYS = Object.keys(PIPELINES).sort(function (a, b) {
    return b.length - a.length;
  });

  function extractToolKeysFromText(text) {
    var hits = [];
    var seen = {};
    var str = String(text || '');
    var lower = str.toLowerCase();

    // 1. Match known PIPELINES keys longest-first (handles LibreChat DOM joining
    //    `<span>Ran arkib_enhance_image</span><span>in arkib-tools</span>` into `arkib_enhance_imagein`)
    KNOWN_PIPELINE_KEYS.forEach(function (k) {
      var idx = lower.indexOf(k);
      while (idx !== -1) {
        var before = idx > 0 ? lower.charAt(idx - 1) : ' ';
        var afterStr = lower.slice(idx + k.length);
        var beforeOk = !/[a-z0-9_]/.test(before);
        var afterOk = afterStr === '' || /^[^a-z0-9_]/.test(afterStr) || /^in(?:\s|$|[^a-z0-9_])/.test(afterStr);
        if (beforeOk && afterOk) {
          if (!seen[k]) {
            seen[k] = true;
            hits.push({ idx: idx, key: k });
          }
          break;
        }
        idx = lower.indexOf(k, idx + 1);
      }
    });

    // 2. Fallback scan for any unknown/future `arkib_*` or `rojakface_*` tools
    var re = /\b((?:arkib|rojakface)_[a-z0-9_]+)\b/gi;
    var m;
    while ((m = re.exec(str)) !== null) {
      var k = m[1].toLowerCase();
      // Skip if this token is simply a known key glued to adjacent span text (e.g. "arkib_list_identitiesran", "arkib_enhance_imagein")
      var gluedKnown = KNOWN_PIPELINE_KEYS.some(function (known) {
        return k.indexOf(known) === 0 && k.length > known.length;
      });
      if (gluedKnown) continue;
      // Strip glued LibreChat suffixes like "in", "ran", "running", "failed", "cancelled"
      if (!PIPELINES[k]) {
        var stripped = k.replace(/(?:in|ran|running|failed|cancelled)$/i, '');
        if (stripped && stripped !== k && (PIPELINES[stripped] || /^\s+arkib-tools\b/.test(lower.slice(m.index + m[0].length)))) {
          k = stripped;
        }
      }
      if (!seen[k]) {
        seen[k] = true;
        hits.push({ idx: m.index, key: k });
      }
    }

    hits.sort(function (a, b) { return a.idx - b.idx; });
    var found = hits.map(function (h) { return h.key; });

    if (!found.length) {
      var generic = str.match(/\b(?:Ran|Running|Preparing|Calling|Failed)\s+([a-z][a-z0-9_-]{2,})/i);
      if (generic && generic[1] && generic[1].indexOf('_') !== -1) {
        var gk = generic[1].toLowerCase().replace(/in$/, '');
        if (gk && !seen[gk]) found.push(gk);
      }
    }
    return found;
  }

  function detectPhaseAndDuration(text) {
    var str = String(text || '');
    var phase = 'done';
    if (/\bFailed\b/i.test(str)) phase = 'failed';
    else if (/\bCancelled\b/i.test(str)) phase = 'cancelled';
    else if (/\b(Running|Preparing|Calling|Checking)\b/i.test(str) && !/\bRan\b/i.test(str)) phase = 'running';

    var durMatch = str.match(/\b(\d+(?:\.\d+)?\s*(?:ms|s|m))\b/);
    var dur = durMatch ? durMatch[1] : '';
    return { phase: phase, duration: dur };
  }

  function buildCombinedFlow(toolKeys) {
    var steps = [];
    var seenStep = {};
    var lastDone = 'Processing complete';
    var lastFailed = 'Unable to complete request';
    var breadcrumb = ['Archive', 'Processing'];
    toolKeys.forEach(function (k) {
      var p = getPipelineForTool(k);
      if (p.breadcrumb && p.breadcrumb.length) breadcrumb = p.breadcrumb;
      p.steps.forEach(function (st) {
        if (!seenStep[st]) {
          seenStep[st] = true;
          steps.push(st);
        }
      });
      lastDone = p.done;
      lastFailed = p.failed;
    });
    return { breadcrumb: breadcrumb, steps: steps, done: lastDone, failed: lastFailed };
  }

  function renderBreadcrumbHtml(crumbs) {
    if (!Array.isArray(crumbs) || !crumbs.length) return '';
    return '<nav class="arkib-flow-crumbs" aria-label="Workflow breadcrumb">' +
      crumbs.map(function (c, i) {
        var isLast = i === crumbs.length - 1;
        return '<span class="arkib-flow-crumb' + (isLast ? ' is-current' : '') + '">' + escHtml(c) + '</span>' +
          (isLast ? '' : '<span class="arkib-flow-crumb-sep">' + CRUMB_SEP_SVG + '</span>');
      }).join('') +
      '</nav>';
  }

  // ─── A2UI (Agent-to-User Interface) Declarative Surface Engine ────────────
  // Follows https://github.com/a2ui-project/a2ui Basic Catalog:
  // Card, Breadcrumbs, ChoicePicker (single -> Radio, multiple -> Checkbox),
  // CheckBox modifier, Button (primary / default) + live chat action dispatch.
  function dispatchPromptToLibreChat(promptText) {
    var clean = String(promptText || '').trim();
    if (!clean) return false;
    var ta = document.querySelector('textarea[data-testid="text-input"]') ||
      document.getElementById('prompt-textarea') ||
      document.querySelector('form textarea:not(#rf-admin-stage textarea):not(#ac-drawer textarea)') ||
      document.querySelector('form [contenteditable="true"]:not(#rf-admin-stage *):not(#ac-drawer *)');
    if (!ta) {
      try { console.warn('[ArkibVision] Active chat composer not found for quick-action prompt:', clean); } catch (_) {}
      return false;
    }

    if (ta.tagName === 'TEXTAREA' || ta.tagName === 'INPUT') {
      var proto = ta.tagName === 'INPUT' ? window.HTMLInputElement.prototype : window.HTMLTextAreaElement.prototype;
      var setter = Object.getOwnPropertyDescriptor(proto, 'value');
      if (setter && setter.set) setter.set.call(ta, clean);
      else ta.value = clean;
      ta.dispatchEvent(new Event('input', { bubbles: true }));
      ta.dispatchEvent(new Event('change', { bubbles: true }));
    } else if (ta.isContentEditable) {
      ta.textContent = clean;
      ta.dispatchEvent(new Event('input', { bubbles: true }));
      ta.dispatchEvent(new Event('change', { bubbles: true }));
    }
    ta.focus();

    function tryClickSend(attempt) {
      var form = ta.closest && ta.closest('form');
      var sendBtn = (form && form.querySelector('button[data-testid="send-button"]:not(:disabled), button[aria-label*="Send" i]:not(:disabled), button[type="submit"]:not(:disabled)')) ||
        document.querySelector('button[data-testid="send-button"]:not(:disabled), button[aria-label*="Send" i]:not(:disabled)');
      if (sendBtn) {
        sendBtn.click();
        return;
      }
      if (attempt < 2) {
        setTimeout(function () { tryClickSend(attempt + 1); }, 140);
        return;
      }
      ta.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true }));
    }
    setTimeout(function () { tryClickSend(0); }, 100);
    return true;
  }

  function prefillComposerPrompt(promptText) {
    var clean = String(promptText || '');
    var ta = document.getElementById('prompt-textarea') ||
      document.querySelector('form textarea:not(#rf-admin-stage textarea):not(#ac-drawer textarea)');
    if (!ta) return false;
    if (ta.tagName === 'TEXTAREA' || ta.tagName === 'INPUT') {
      var setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value');
      if (setter && setter.set) setter.set.call(ta, clean);
      else ta.value = clean;
      ta.dispatchEvent(new Event('input', { bubbles: true }));
      ta.dispatchEvent(new Event('change', { bubbles: true }));
      ta.focus();
      try { ta.setSelectionRange(clean.length, clean.length); } catch (_) {}
    } else if (ta.isContentEditable) {
      ta.textContent = clean;
      ta.dispatchEvent(new Event('input', { bubbles: true }));
      ta.focus();
    }
    return true;
  }

  function extractAmbiguousPersonChoices(mdBody, turnText) {
    var txt = String(turnText || (mdBody ? mdBody.textContent : '') || '');
    if (!txt) return [];
    var looksAmbiguous = /(tidak dapat mengenal pasti|terdapat\s+(?:dua|tiga|empat|lima|beberapa|\d+)\s+entri|yang mungkin dimaksudkan|ambiguous|multiple\s+(?:matching\s+)?(?:identit|entr|profile)|which\s+(?:one|person)|mana satu|sila pastikan nama|lebih daripada satu)/i.test(txt);
    if (!looksAmbiguous) return [];

    var seen = {};
    var names = [];
    var skipRe = /^(nota|note|amaran|warning|tip|contoh|example|field|value|image|gambar|profil|profile|entri|identiti|identity|status|cadangan|pilihan)$/i;

    function addCandidate(raw) {
      var clean = String(raw || '')
        .replace(/^["'“”‘’•\-–—\d.)\s]+/, '')
        .replace(/["'“”‘’.,:;!?)\s]+$/, '')
        .trim();
      if (clean.length < 2 || clean.length > 60) return;
      if (skipRe.test(clean)) return;
      if (clean.indexOf('http') === 0 || /@|\//.test(clean)) return;
      var key = clean.toLowerCase();
      if (seen[key]) return;
      seen[key] = true;
      names.push(clean);
    }

    if (mdBody) {
      mdBody.querySelectorAll('strong, b').forEach(function (el) {
        if (el.closest('table')) return;
        addCandidate(el.textContent || '');
      });
      if (names.length < 2) {
        mdBody.querySelectorAll('li').forEach(function (li) {
          var firstLine = (li.textContent || '').split(/[\n–—:(]/)[0];
          if (firstLine && firstLine.trim().split(/\s+/).length <= 5) {
            addCandidate(firstLine);
          }
        });
      }
    }

    return names.length >= 2 ? names.slice(0, 8) : [];
  }

  function buildDisambiguationSpec(candidates) {
    var options = candidates.map(function (name, idx) {
      return {
        id: 'cand_' + idx,
        label: name,
        description: 'Paparkan profil lengkap dan semua gambar rujukan bagi ' + name,
        prompt: 'Tunjukkan profil lengkap dan semua gambar rujukan untuk ' + name + '.'
      };
    });
    options.push({
      id: '__other_person__',
      label: 'Individu lain (Another person)',
      description: 'Taip nama penuh individu lain yang ingin anda cari dalam arkib',
      customInputPlaceholder: 'Taip nama penuh individu (cth: Datuk Seri …)',
      customPromptPrefix: 'Tunjukkan profil lengkap dan semua gambar rujukan untuk '
    });
    return {
      surfaceId: 'identity-disambiguate-' + candidates.join('_').toLowerCase().replace(/[^a-z0-9]+/g, '_').slice(0, 48),
      breadcrumb: ['Arkib', 'Direktori Identiti', 'Pilih Individu'],
      title: 'Individu mana yang anda maksudkan?',
      subtitle: 'Pilih salah satu nama di bawah untuk terus paparkan profil & semua gambar rujukan, atau pilih Individu lain.',
      badge: 'Pilihan Tunggal',
      choicePicker: {
        selectionMode: 'single',
        defaultValue: 'cand_0',
        options: options
      },
      primaryButton: 'Paparkan Profil'
    };
  }

  function buildImageActionPickerSpec() {
    return {
      surfaceId: 'image-only-intent-picker',
      breadcrumb: ['Arkib', 'Gambar Dimuat Naik', 'Pilih Tindakan'],
      title: 'Apakah tindakan yang anda ingin jalankan ke atas gambar ini?',
      subtitle: 'Pilih satu tindakan di bawah supaya sistem hanya menjalankan alat yang diperlukan (jimat token & masa).',
      badge: 'Pilihan Tunggal',
      choicePicker: {
        selectionMode: 'single',
        defaultValue: 'face_id',
        options: [
          {
            id: 'face_id',
            label: 'Kenal Pasti Wajah (Cam Wajah)',
            description: 'Padankan wajah dalam gambar dengan direktori identiti arkib',
            prompt: 'Kenal pasti wajah dalam gambar yang dimuat naik dan paparkan profil arkib yang sepadan.'
          },
          {
            id: 'jawi_ocr',
            label: 'Baca Tulisan Jawi / Transkripsi OCR',
            description: 'Ekstrak teks Jawi asal dahulu, kemudian transkripsikan ke Bahasa Melayu (DBP)',
            prompt: 'Baca dan transkripsikan tulisan Jawi atau teks dokumen dalam gambar ini ke Bahasa Melayu (DBP).'
          },
          {
            id: 'enhance_2x',
            label: 'Pulih & Tajamkan Gambar (2×)',
            description: 'Tingkatkan kejelasan gambar dan paparkan perbandingan sebelum & selepas',
            prompt: 'Pulihkan, tajamkan, dan tingkatkan kualiti gambar ini (2×) serta paparkan perbandingan sebelum dan selepas.'
          },
          {
            id: 'deyellow',
            label: 'Buang Kesan Kuning & Pulih Warna',
            description: 'Hilangkan kekuningan pada gambar atau dokumen lama',
            prompt: 'Hilangkan kesan kuning dan pulihkan warna asal gambar arkib ini serta paparkan perbandingan sebelum dan selepas.'
          },
          {
            id: 'quality',
            label: 'Semak Kualiti & Tahap Pemuliharaan',
            description: 'Nilai tahap kerosakan, kekaburan, dan keutamaan pemuliharaan gambar',
            prompt: 'Semak kualiti, tahap kerosakan, dan keperluan pemuliharaan gambar arkib ini.'
          },
          {
            id: 'auth',
            label: 'Semak Ketulenan & Forensik Gambar',
            description: 'Kesan tanda suntingan, manipulasi, atau imej janaan AI',
            prompt: 'Semak ketulenan gambar ini dan analisis sebarang tanda suntingan atau manipulasi.'
          },
          {
            id: 'open_enroll',
            label: 'Daftar Individu Baru di Arkib Canvas (0 Token AI)',
            description: 'Buka terus borang pendaftaran wajah di Arkib Canvas tanpa menggunakan token AI',
            openCanvasMode: 'enroll'
          }
        ]
      },
      primaryButton: 'Jalankan Tindakan'
    };
  }

  function buildA2UISpecForTools(toolKeys, turnText, mdBody) {
    if (!Array.isArray(toolKeys) || !toolKeys.length) return null;
    var primary = toolKeys[toolKeys.length - 1];
    var bodyTxt = String(turnText || '');

    // Priority check: Dedicated image-only action chooser tool
    if (primary === 'arkib_choose_image_action') {
      return buildImageActionPickerSpec();
    }

    // Priority check: Ambiguous person lookup (e.g. Lando Norris vs Lando Zawawi)
    var ambCandidates = extractAmbiguousPersonChoices(mdBody, bodyTxt);
    if (ambCandidates.length >= 2) {
      return buildDisambiguationSpec(ambCandidates);
    }

    if (primary === 'arkib_enhance_image') {
      // Replaced by the context-aware shadcn Questionnaire (sh-q-inline) rendered from actual reply content
      return null;
    }

    if (primary === 'arkib_assess_conservation' || primary === 'arkib_analyze_image' || primary === 'arkib_detect_authenticity') {
      return {
        surfaceId: 'inspect-followup',
        breadcrumb: ['Archive', 'Inspection', 'Follow-Up Actions'],
        title: 'Recommended Archival Follow-Up',
        subtitle: 'Tick one or more checks to run on this uploaded image.',
        badge: 'Multi-Select',
        choicePicker: {
          selectionMode: 'multiple',
          defaultValues: ['enhance'],
          options: [
            {
              id: 'enhance',
              label: 'Enhance & restore image clarity',
              description: 'Automatically sharpen, denoise, and improve readability',
              prompt: 'enhance and restore the uploaded image clarity'
            },
            {
              id: 'auth',
              label: 'Verify authenticity & tampering indicators',
              description: 'Inspect compression consistency, metadata, and editing traces',
              prompt: 'check the uploaded image for authenticity and tampering indicators'
            },
            {
              id: 'ocr',
              label: 'Extract text & Jawi transcription',
              description: 'Read document text, preserve Jawi script, and decode to Standard BM',
              prompt: 'extract text and transcribe any Jawi or document content from the image'
            },
            {
              id: 'faces',
              label: 'Identify faces against archive directory',
              description: 'Match detected people against enrolled archive identities',
              prompt: 'identify any faces in the image against the enrolled archive directory'
            }
          ]
        },
        primaryButton: 'Run Selected Steps'
      };
    }

    if (primary === 'arkib_decode_jawi' || primary === 'arkib_ocr_document') {
      var canvasSid = '';
      if (mdBody) {
        var cLink = mdBody.querySelector('a[href*="#arkib-canvas:ocr:"]');
        if (cLink) {
          var mSid = (cLink.getAttribute('href') || '').match(/#arkib-canvas:ocr:([a-zA-Z0-9_-]+)/);
          if (mSid && mSid[1]) canvasSid = mSid[1];
        }
      }
      return {
        surfaceId: 'jawi-inline-editor',
        kind: 'jawi_editor',
        breadcrumb: ['Arkib', 'Manuskrip & OCR', 'Editor Transkripsi Dalam Chat'],
        title: 'Sunting & Sahkan Transkripsi Jawi / Rumi',
        subtitle: 'Betulkan teks Jawi atau Rumi terus di sini, ajar perkataan kamus DBP, eksport PDF/DOCX, atau simpan ke arkib.',
        canvasSessionId: canvasSid,
        initialReplyText: bodyTxt
      };
    }

    if (primary === 'arkib_identify_faces' || primary === 'arkib_detect_faces') {
      var notFound = /not found|unrecognized|belum didaftar|tidak dijumpai|tiada padanan|no match|unknown/i.test(bodyTxt);
      if (notFound) {
        return {
          surfaceId: 'face-unrecognized-followup',
          breadcrumb: ['Arkib', 'Pengecaman Wajah', 'Langkah Seterusnya'],
          title: 'Wajah Belum Didaftarkan — Pilih Tindakan',
          subtitle: 'Individu ini belum ada dalam direktori arkib. Pilih langkah seterusnya dengan 1 klik.',
          badge: 'Pilihan Tunggal',
          choicePicker: {
            selectionMode: 'single',
            defaultValue: 'open_enroll',
            options: [
              {
                id: 'open_enroll',
                label: 'Daftar individu baru di Arkib Canvas',
                description: 'Buka borang pendaftaran wajah untuk simpan gambar dan maklumat profil terus',
                openCanvasMode: 'enroll'
              },
              {
                id: 'enhance_retry',
                label: 'Pulih & tajamkan gambar dahulu, kemudian cam semula',
                description: 'Sesuai jika gambar asal kabur, gelap, atau beresolusi rendah',
                prompt: 'Pulihkan dan tajamkan gambar potret yang dimuat naik, kemudian kenal pasti wajahnya semula.'
              },
              {
                id: 'auth',
                label: 'Semak ketulenan & kualiti gambar ini',
                description: 'Periksa sama ada gambar asli dan kesan sebarang suntingan',
                prompt: 'Semak ketulenan dan kualiti gambar yang dimuat naik.'
              }
            ]
          },
          primaryButton: 'Teruskan'
        };
      }
      return {
        surfaceId: 'face-followup',
        breadcrumb: ['Arkib', 'Pengecaman Wajah', 'Tindakan Susulan'],
        title: 'Tindakan Susulan Identiti',
        subtitle: 'Pilih tindakan seterusnya yang ingin dijalankan ke atas gambar atau profil ini.',
        badge: 'Pilihan Tunggal',
        choicePicker: {
          selectionMode: 'single',
          defaultValue: 'enhance',
          options: [
            {
              id: 'enhance',
              label: 'Pulih & tajamkan gambar potret (2×)',
              description: 'Tingkatkan kejelasan wajah dan paparkan perbandingan sebelum & selepas',
              prompt: 'Pulihkan dan tajamkan gambar potret terakhir ini (2×) serta paparkan perbandingan sebelum dan selepas.'
            },
            {
              id: 'auth',
              label: 'Semak ketulenan & forensik gambar',
              description: 'Sahkan ketulenan gambar dan periksa tanda suntingan atau manipulasi',
              prompt: 'Semak ketulenan dan analisis forensik gambar potret terakhir yang dimuat naik.'
            },
            {
              id: 'add_photo_canvas',
              label: 'Tambah gambar ini ke profil sedia ada (Arkib Canvas)',
              description: 'Buka Arkib Canvas untuk menambah sudut wajah baru pada profil tanpa mengubah maklumat lama',
              openCanvasMode: 'enroll'
            }
          ]
        },
        primaryButton: 'Teruskan'
      };
    }

    if (primary === 'arkib_search_identity' || primary === 'arkib_list_identities') {
      return {
        surfaceId: 'identity-dir-followup',
        breadcrumb: ['Arkib', 'Direktori Identiti', 'Tindakan Susulan'],
        title: 'Cadangan Langkah Seterusnya',
        subtitle: 'Pilih tindakan pantas berkaitan rekod identiti arkib.',
        badge: 'Pilihan Tunggal',
        choicePicker: {
          selectionMode: 'single',
          defaultValue: primary === 'arkib_search_identity' ? 'all_photos' : 'open_enroll',
          options: [
            {
              id: 'all_photos',
              label: 'Paparkan semua gambar rujukan individu ini',
              description: 'Muatkan semua gambar rujukan tersimpan bagi individu yang baru dicari tanpa had',
              prompt: 'Tunjukkan semua gambar rujukan yang ada dalam arkib untuk individu ini tanpa had.'
            },
            {
              id: 'open_enroll',
              label: 'Daftar individu baru atau tambah foto di Arkib Canvas',
              description: 'Buka panel pendaftaran wajah untuk muat naik dan daftar gambar',
              openCanvasMode: 'enroll'
            },
            {
              id: 'list_all',
              label: 'Paparkan semua profil identiti dalam arkib',
              description: 'Lihat senarai lengkap individu yang berdaftar dalam direktori',
              prompt: 'Senaraikan semua profil identiti yang berdaftar dalam arkib.'
            },
            {
              id: 'integrity',
              label: 'Semak integriti keselamatan arkib (SHA-256)',
              description: 'Sahkan semua rekod dan gambar arkib kekal utuh tanpa pengubahsuaian',
              prompt: 'Semak integriti keselamatan semua fail dan rekod dalam arkib.'
            }
          ]
        },
        primaryButton: 'Jalankan'
      };
    }

    if (primary === 'arkib_search_documents' || primary === 'arkib_summarize_document' || primary === 'arkib_search_locations') {
      return {
        surfaceId: 'records-followup',
        breadcrumb: ['Arkib', 'Rekod & Lokasi', 'Tindakan Susulan'],
        title: 'Cadangan Tindakan Rekod',
        subtitle: 'Pilih tindakan susulan untuk meneruskan semakan arkib anda.',
        badge: 'Pilihan Tunggal',
        choicePicker: {
          selectionMode: 'single',
          defaultValue: 'open_ocr',
          options: [
            {
              id: 'open_ocr',
              label: 'Buka Workbench Jawi & Transkripsi (Arkib Canvas)',
              description: 'Semak, sunting, dan eksport transkripsi rasmi ke PDF atau DOCX',
              openCanvasMode: 'ocr'
            },
            {
              id: 'open_compare',
              label: 'Bandingkan versi dokumen sebelum & selepas',
              description: 'Buka Studio Perbandingan untuk semak perbezaan gambar atau dokumen',
              openCanvasMode: 'compare'
            },
            {
              id: 'integrity',
              label: 'Semak integriti fail arkib',
              description: 'Jalankan pengesahan semakan integriti SHA-256 bagi simpanan arkib',
              prompt: 'Semak integriti keselamatan semua fail dan rekod dalam arkib.'
            }
          ]
        },
        primaryButton: 'Teruskan'
      };
    }

    return null;
  }

  var CHAT_API_ORIGIN = (window.location.hostname === '127.0.0.1' || window.location.hostname === 'localhost')
    ? ('http://' + window.location.hostname + ':8005')
    : 'http://127.0.0.1:8005';

  function cleanJawiOrRumiLine(line) {
    var s = String(line || '').trim();
    if (!s) return '';
    // Remove rendered Canvas CTA / Workbench banner text that may be concatenated into innerText
    s = s.replace(/\s*Jawi OCR Workbench[\s\S]*$/i, '').trim();
    s = s.replace(/\s*Open in Jawi OCR Workbench[\s\S]*$/i, '').trim();
    s = s.replace(/\s*Edit Jawi\s*&\s*Rumi side-by-side[\s\S]*$/i, '').trim();
    s = s.replace(/\s*Export DOCX\s*\/\s*PDF[\s\S]*$/i, '').trim();
    // Strip markdown bold/heading markers & leading field labels
    s = s.replace(/^[*_#>\-\s]+/, '').trim();
    s = s.replace(/^(?:Teks\s+Jawi(?:\s*\([^)]*\))?|Tulisan\s+Jawi|Jawi|Transkripsi\s+Rumi(?:\s*\([^)]*\))?|Terjemahan\s+Rumi(?:\s*\([^)]*\))?|Rumi(?:\s*\([^)]*\))?)\s*:\s*/i, '').trim();
    s = s.replace(/^\*+\s*|\s*\*+$/g, '').trim();
    return s;
  }

  function splitJawiAndRumiFromReply(rawText) {
    var lines = String(rawText || '').split(/\r?\n/).map(function (l) { return l.trim(); }).filter(Boolean);
    var jawiLines = [];
    var rumiLines = [];
    lines.forEach(function (line) {
      if (/^\[?open\b.*(?:canvas|workbench)\]?$/i.test(line)
        || /^buka\b.*(?:canvas|workbench)/i.test(line)
        || /^jawi ocr workbench/i.test(line)
        || /^edit jawi\s*&\s*rumi/i.test(line)
        || /^export docx\s*\/\s*pdf/i.test(line)
        || /^open$/i.test(line)) {
        return;
      }
      var cleaned = cleanJawiOrRumiLine(line);
      if (!cleaned) return;
      // Skip standalone label-only lines (e.g. "Teks Jawi:" or "Transkripsi Rumi (DBP):")
      if (/^(?:Teks\s+Jawi|Tulisan\s+Jawi|Jawi|Transkripsi\s+Rumi|Terjemahan\s+Rumi|Rumi)(?:\s*\([^)]*\))?\s*:?$/i.test(cleaned)) {
        return;
      }
      if (/[\u0600-\u06FF\u0750-\u077F]/.test(cleaned)) {
        jawiLines.push(cleaned);
      } else {
        rumiLines.push(cleaned);
      }
    });
    return {
      jawi: jawiLines.join('\n'),
      rumi: rumiLines.join('\n')
    };
  }

  function computeChatWordDiff(beforeText, afterText) {
    var a = String(beforeText || '').trim() ? String(beforeText || '').trim().split(/\s+/) : [];
    var b = String(afterText || '').trim() ? String(afterText || '').trim().split(/\s+/) : [];
    var m = a.length;
    var n = b.length;
    if (m * n > 90000) {
      return {
        changes: (beforeText !== afterText) ? 1 : 0,
        html: beforeText === afterText
          ? escHtml(afterText)
          : '<del>' + escHtml(beforeText) + '</del> <ins>' + escHtml(afterText) + '</ins>'
      };
    }
    var dp = [];
    for (var i = 0; i <= m; i++) {
      dp[i] = new Array(n + 1);
      for (var j = 0; j <= n; j++) dp[i][j] = 0;
    }
    for (var i2 = m - 1; i2 >= 0; i2--) {
      for (var j2 = n - 1; j2 >= 0; j2--) {
        dp[i2][j2] = (a[i2] === b[j2]) ? (dp[i2 + 1][j2 + 1] + 1) : Math.max(dp[i2 + 1][j2], dp[i2][j2 + 1]);
      }
    }
    var parts = [];
    var changes = 0;
    var x = 0;
    var y = 0;
    while (x < m && y < n) {
      if (a[x] === b[y]) {
        parts.push(escHtml(a[x]));
        x++; y++;
      } else if (dp[x + 1][y] >= dp[x][y + 1]) {
        parts.push('<del>' + escHtml(a[x]) + '</del>');
        changes++;
        x++;
      } else {
        parts.push('<ins>' + escHtml(b[y]) + '</ins>');
        changes++;
        y++;
      }
    }
    while (x < m) { parts.push('<del>' + escHtml(a[x++]) + '</del>'); changes++; }
    while (y < n) { parts.push('<ins>' + escHtml(b[y++]) + '</ins>'); changes++; }
    return { changes: changes, html: parts.join(' ') };
  }

  function renderA2UIJawiEditor(container, spec) {
    var uid = 'a2jw_' + Math.random().toString(36).slice(2, 8);
    var split = splitJawiAndRumiFromReply(spec.initialReplyText || '');
    var stateJ = {
      sessionId: spec.canvasSessionId || 'latest',
      jawiText: (split.jawi || '').replace(/[\u064B-\u065F\u0670\u06D6-\u06ED]/g, '').trim(),
      rumiText: (split.rumi || '').trim(),
      lexiconPairs: []
    };

    var jawiSpecial = { 'چ': 1, 'ڠ': 1, 'ڤ': 1, 'ݢ': 1, 'ۏ': 1, 'ڽ': 1 };
    var jawiRows = [
      ['ا', 'ب', 'ت', 'ة', 'ث', 'ج', 'چ', 'ح', 'خ', 'د', 'ذ', 'ر', 'ز'],
      ['س', 'ش', 'ص', 'ض', 'ط', 'ظ', 'ع', 'غ', 'ڠ', 'ف', 'ڤ', 'ق', 'ک', 'ݢ'],
      ['ل', 'م', 'ن', 'و', 'ۏ', 'ه', 'ء', 'ي', 'ى', 'ڽ']
    ];
    var kbdRowsHtml = jawiRows.map(function (row, idx) {
      var btns = row.map(function (ch) {
        var sp = jawiSpecial[ch]
          ? ' style="border-color:rgba(99,102,241,0.55);background:rgba(99,102,241,0.14);font-weight:700"'
          : '';
        return '<button type="button" class="a2ui-jawi-key" data-jw-key="' + ch + '" title="Sisip huruf ' + ch + '"' + sp + '>' + ch + '</button>';
      }).join('');
      if (idx === 2) {
        btns +=
          '<button type="button" class="a2ui-jawi-key" data-jw-key=" " title="Ruang" style="min-width:56px;font-size:11px;font-family:inherit">Ruang</button>' +
          '<button type="button" class="a2ui-jawi-key" data-jw-act="bksp" title="Padam satu huruf" style="min-width:58px;font-size:11px;font-family:inherit">⌫ Padam</button>' +
          '<button type="button" class="a2ui-jawi-key" data-jw-act="clear" title="Kosongkan medan Jawi" style="min-width:68px;font-size:11px;font-family:inherit">Kosongkan</button>';
      }
      return '<div style="display:flex;flex-wrap:wrap;gap:4px;justify-content:center;direction:rtl">' + btns + '</div>';
    }).join('');

    container.innerHTML =
      '<div class="a2ui-jawi-card" style="padding:12px 14px;gap:10px">' +
      '<div class="a2ui-jawi-pane-head" style="margin:0">' +
      '<div><strong style="font-size:13px">Ajar Kamus Jawi → Rumi DBP</strong>' +
      '<div style="font-size:11.5px;color:var(--sh-muted-fg)">Simpan pasangan perkataan Jawi &amp; ejaan Rumi DBP ke kamus sistem</div></div>' +
      '<button type="button" class="a2ui-jawi-btn" id="' + uid + '_kbd_toggle" style="font-size:11.5px;padding:4px 9px">Sembunyi Papan Kekunci</button>' +
      '</div>' +
      '<div class="a2ui-jawi-lex-row">' +
      '<input type="text" class="a2ui-jawi-inp" dir="rtl" id="' + uid + '_lex_j" placeholder="Perkataan Jawi (cth: متهاري)"/>' +
      '<input type="text" class="a2ui-jawi-inp" id="' + uid + '_lex_r" placeholder="Ejaan Rumi DBP (cth: matahari)"/>' +
      '<button type="button" class="a2ui-jawi-btn" id="' + uid + '_lex_add">+ Tambah</button>' +
      '</div>' +
      '<div id="' + uid + '_kbd" style="display:flex;flex-direction:column;gap:5px;padding:8px;border:1px solid var(--sh-border,rgba(148,163,184,0.22));border-radius:8px;background:rgba(15,23,42,0.35)">' +
      kbdRowsHtml +
      '</div>' +
      '<div class="a2ui-jawi-lex-list" id="' + uid + '_lex_list"></div>' +
      '<div class="a2ui-jawi-foot" style="padding-top:4px;border:none">' +
      '<button type="button" class="a2ui-jawi-btn is-primary" id="' + uid + '_save" style="display:none">Simpan ke Kamus DBP</button>' +
      '<span class="a2ui-jawi-status" id="' + uid + '_status"></span>' +
      '</div></div>';

    var lexJ = container.querySelector('#' + uid + '_lex_j');
    var lexR = container.querySelector('#' + uid + '_lex_r');
    var lexList = container.querySelector('#' + uid + '_lex_list');
    var saveBtn = container.querySelector('#' + uid + '_save');
    var statusEl = container.querySelector('#' + uid + '_status');
    var kbdWrap = container.querySelector('#' + uid + '_kbd');
    var kbdToggle = container.querySelector('#' + uid + '_kbd_toggle');
    if (kbdToggle && kbdWrap) {
      kbdToggle.onclick = function () {
        var hidden = kbdWrap.style.display === 'none';
        kbdWrap.style.display = hidden ? 'flex' : 'none';
        kbdToggle.textContent = hidden ? 'Sembunyi Papan Kekunci' : 'Papan Kekunci Jawi';
      };
    }

    function setStatus(msg, isErr) {
      if (!statusEl) return;
      statusEl.textContent = msg || '';
      statusEl.className = 'a2ui-jawi-status' + (isErr ? ' is-err' : '');
    }

    function drawLexChips() {
      if (!lexList) return;
      lexList.innerHTML = stateJ.lexiconPairs.map(function (p, i) {
        return '<span class="a2ui-jawi-lex-chip"><span dir="rtl">' + escHtml(p.jawi) + '</span> → ' + escHtml(p.rumi) +
          ' <b data-jw-rm="' + i + '" title="Buang">×</b></span>';
      }).join('');
      lexList.querySelectorAll('[data-jw-rm]').forEach(function (rm) {
        rm.onclick = function () {
          stateJ.lexiconPairs.splice(parseInt(rm.getAttribute('data-jw-rm'), 10), 1);
          drawLexChips();
        };
      });
      if (saveBtn) saveBtn.style.display = stateJ.lexiconPairs.length ? '' : 'none';
    }

    container.querySelectorAll('[data-jw-key]').forEach(function (kbtn) {
      kbtn.onclick = function () {
        var ch = kbtn.getAttribute('data-jw-key') || '';
        if (!lexJ) return;
        var sPos = typeof lexJ.selectionStart === 'number' ? lexJ.selectionStart : lexJ.value.length;
        var ePos = typeof lexJ.selectionEnd === 'number' ? lexJ.selectionEnd : lexJ.value.length;
        lexJ.value = lexJ.value.slice(0, sPos) + ch + lexJ.value.slice(ePos);
        lexJ.focus();
        lexJ.selectionStart = lexJ.selectionEnd = sPos + ch.length;
      };
    });
    container.querySelectorAll('[data-jw-act]').forEach(function (abtn) {
      abtn.onclick = function () {
        if (!lexJ) return;
        var act = abtn.getAttribute('data-jw-act');
        if (act === 'clear') {
          lexJ.value = '';
          lexJ.focus();
          return;
        }
        if (act === 'bksp') {
          var sPos = typeof lexJ.selectionStart === 'number' ? lexJ.selectionStart : lexJ.value.length;
          var ePos = typeof lexJ.selectionEnd === 'number' ? lexJ.selectionEnd : lexJ.value.length;
          if (sPos !== ePos) {
            lexJ.value = lexJ.value.slice(0, sPos) + lexJ.value.slice(ePos);
            lexJ.focus();
            lexJ.selectionStart = lexJ.selectionEnd = sPos;
          } else if (sPos > 0) {
            lexJ.value = lexJ.value.slice(0, sPos - 1) + lexJ.value.slice(ePos);
            lexJ.focus();
            lexJ.selectionStart = lexJ.selectionEnd = sPos - 1;
          }
        }
      };
    });

    function addLexPair() {
      var j = (lexJ && lexJ.value || '').replace(/[\u064B-\u065F\u0670]/g, '').trim();
      var r = (lexR && lexR.value || '').trim();
      if (!j || !r) {
        setStatus('Masukkan kedua-dua perkataan Jawi dan ejaan Rumi DBP.', true);
        (!j ? lexJ : lexR).focus();
        return;
      }
      stateJ.lexiconPairs.push({ jawi: j, rumi: r });
      lexJ.value = '';
      lexR.value = '';
      setStatus('', false);
      drawLexChips();
      lexJ.focus();
    }

    container.querySelector('#' + uid + '_lex_add').onclick = addLexPair;
    if (lexR) lexR.addEventListener('keydown', function (e) { if (e.key === 'Enter') { e.preventDefault(); addLexPair(); } });

    saveBtn.onclick = async function () {
      if (!stateJ.lexiconPairs.length) return;
      saveBtn.disabled = true;
      setStatus('Menyimpan ke kamus DBP…', false);
      try {
        var resp = await fetch(CHAT_API_ORIGIN + '/canvas/api/submit-ocr-edit', {
          method: 'POST',
          credentials: 'include',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            session_id: stateJ.sessionId || 'latest',
            document_slug: null,
            document_title: null,
            edited_jawi_text: stateJ.jawiText,
            edited_rumi_text: stateJ.rumiText,
            raw_ocr_text: stateJ.jawiText || stateJ.rumiText || '',
            verified: true,
            change_summary: 'DBP lexicon update (' + stateJ.lexiconPairs.length + ' pairs)',
            include_uploaded_image: false,
            include_refined_image: false,
            include_raw_ocr: false,
            include_jawi: false,
            include_rumi: false,
            include_lexicon: true,
            lexicon_suggestions: stateJ.lexiconPairs,
            notes: null
          })
        });
        var data = await resp.json().catch(function () { return {}; });
        if (resp.ok && data) {
          var nSaved = stateJ.lexiconPairs.length;
          setStatus('Disimpan ke kamus DBP (' + nSaved + ' perkataan).', false);
          if (typeof window.arkibShadcnToast === 'function') {
            window.arkibShadcnToast('Kamus DBP dikemas kini', nSaved + ' pasangan Jawi → Rumi disimpan.', 'success');
          }
          stateJ.lexiconPairs = [];
          drawLexChips();
        } else {
          setStatus('Gagal simpan: ' + (data.reason || resp.status), true);
        }
      } catch (err) {
        setStatus('Ralat rangkaian: ' + err.message, true);
      } finally {
        saveBtn.disabled = false;
      }
    };
  }
  function renderA2UISurface(container, spec) {
    if (!container || !spec) return;
    // Keep only name-disambiguation picker; all follow-up questionnaires use the unified shadcn Questionnaire (sh-q-inline)
    if (spec.kind === 'jawi_editor' || (spec.surfaceId && spec.surfaceId.indexOf('disambig') === -1 && spec.surfaceId.indexOf('ambig') === -1)) {
      container.style.display = 'none';
      return;
    }
    if (!spec.choicePicker) return;
    var picker = spec.choicePicker;
    var isSingle = picker.selectionMode === 'single';
    var groupName = 'a2ui_' + (spec.surfaceId || 's') + '_' + Math.random().toString(36).slice(2, 8);
    var selected = {};
    if (isSingle) {
      if (picker.defaultValue) selected[picker.defaultValue] = true;
      else if (picker.options && picker.options[0]) selected[picker.options[0].id] = true;
    } else {
      (picker.defaultValues || []).forEach(function (id) { selected[id] = true; });
    }
    var modifierChecked = spec.modifier ? !!spec.modifier.checked : false;
    var submittedText = '';
    var customValues = {};

    function draw() {
      var chosenIds = Object.keys(selected).filter(function (k) { return selected[k]; });
      var crumbsHtml = renderBreadcrumbHtml(spec.breadcrumb);
      var optsHtml = (picker.options || []).map(function (opt) {
        var isSel = !!selected[opt.id];
        var inputType = isSingle ? 'radio' : 'checkbox';
        var customInputHtml = (isSel && opt.customInputPlaceholder)
          ? '<div class="a2ui-custom-wrap"><input type="text" class="a2ui-custom-input" data-a2ui-custom="' + escHtml(opt.id) + '" placeholder="' + escHtml(opt.customInputPlaceholder) + '" value="' + escHtml(customValues[opt.id] || '') + '"/></div>'
          : '';
        return '<label class="a2ui-choice-item' + (isSel ? ' is-selected' : '') + '">' +
          '<input type="' + inputType + '" name="' + escHtml(groupName) + '" value="' + escHtml(opt.id) + '"' + (isSel ? ' checked' : '') + '/>' +
          '<span class="a2ui-choice-copy">' +
          '<span class="a2ui-choice-label">' + escHtml(opt.label) + '</span>' +
          (opt.description ? '<span class="a2ui-choice-desc">' + escHtml(opt.description) + '</span>' : '') +
          customInputHtml +
          '</span></label>';
      }).join('');

      var modHtml = spec.modifier
        ? '<label class="a2ui-modifier-row"><input type="checkbox" data-a2ui-mod="1"' + (modifierChecked ? ' checked' : '') + '/><span>' + escHtml(spec.modifier.label) + '</span></label>'
        : '';

      var btnLabel = spec.primaryButton || 'Continue';
      if (!isSingle && chosenIds.length > 0) {
        btnLabel = btnLabel + ' (' + chosenIds.length + ')';
      }

      container.innerHTML =
        '<div class="a2ui-card">' +
        crumbsHtml +
        '<div class="a2ui-card-head">' +
        '<div><h4 class="a2ui-title">' + escHtml(spec.title || 'Next Steps') + '</h4>' +
        (spec.subtitle ? '<p class="a2ui-sub">' + escHtml(spec.subtitle) + '</p>' : '') + '</div>' +
        (spec.badge ? '<span class="a2ui-badge">' + escHtml(spec.badge) + '</span>' : '') +
        '</div>' +
        '<div class="a2ui-choice-list">' + optsHtml + '</div>' +
        modHtml +
        '<div class="a2ui-divider"></div>' +
        '<div class="a2ui-actions">' +
        (submittedText ? '<span class="a2ui-sent-note">' + CHECK_SM_SVG + '<span>' + escHtml(submittedText) + '</span></span>' : '') +
        '<button type="button" class="a2ui-btn a2ui-btn-primary" data-a2ui-submit="1"' + (chosenIds.length === 0 ? ' disabled' : '') + '>' + escHtml(btnLabel) + '</button>' +
        '</div></div>';

      container.querySelectorAll('.a2ui-choice-item input[type="radio"], .a2ui-choice-item input[type="checkbox"]').forEach(function (inp) {
        inp.onchange = function () {
          if (isSingle) {
            selected = {};
            selected[inp.value] = true;
          } else {
            selected[inp.value] = inp.checked;
          }
          submittedText = '';
          draw();
          var customEl = container.querySelector('[data-a2ui-custom="' + inp.value + '"]');
          if (customEl) {
            setTimeout(function () { customEl.focus(); }, 20);
          }
        };
      });
      container.querySelectorAll('[data-a2ui-custom]').forEach(function (txtInp) {
        txtInp.onclick = function (e) { e.stopPropagation(); };
        txtInp.oninput = function () {
          customValues[txtInp.getAttribute('data-a2ui-custom')] = txtInp.value;
        };
        txtInp.onkeydown = function (e) {
          if (e.key === 'Enter') {
            e.preventDefault();
            var sb = container.querySelector('[data-a2ui-submit]');
            if (sb) sb.click();
          }
        };
      });
      var modEl = container.querySelector('[data-a2ui-mod]');
      if (modEl) {
        modEl.onchange = function () { modifierChecked = modEl.checked; };
      }
      var subBtn = container.querySelector('[data-a2ui-submit]');
      if (subBtn) {
        subBtn.onclick = function () {
          var chosenOpts = (picker.options || []).filter(function (o) { return selected[o.id]; });
          if (!chosenOpts.length) return;
          if (isSingle && chosenOpts[0].openCanvasMode && typeof window.ArkibOpenCanvas === 'function') {
            window.ArkibOpenCanvas(chosenOpts[0].openCanvasMode, 'new', false);
            submittedText = 'Arkib Canvas dibuka';
            draw();
            return;
          }
          if (isSingle && chosenOpts[0].customInputPlaceholder) {
            var typed = String(customValues[chosenOpts[0].id] || '').trim();
            if (!typed) {
              var cEl = container.querySelector('[data-a2ui-custom="' + chosenOpts[0].id + '"]');
              if (cEl) {
                cEl.focus();
                cEl.placeholder = 'Sila taip nama penuh individu di sini…';
              } else {
                prefillComposerPrompt(chosenOpts[0].customPromptPrefix || 'Tunjukkan profil arkib untuk ');
              }
              return;
            }
            var customPrompt = (chosenOpts[0].customPromptPrefix || 'Tunjukkan profil lengkap untuk ') + typed + '.';
            if (dispatchPromptToLibreChat(customPrompt)) {
              submittedText = 'Dihantar kepada pembantu';
              draw();
            }
            return;
          }
          var finalPrompt = '';
          if (isSingle) {
            finalPrompt = chosenOpts[0].prompt || chosenOpts[0].label;
          } else if (chosenOpts.length === 1) {
            finalPrompt = 'Please ' + (chosenOpts[0].prompt || chosenOpts[0].label) + '.';
          } else {
            finalPrompt = 'Please perform these steps in order: ' + chosenOpts.map(function (o, i) {
              return (i + 1) + ') ' + (o.prompt || o.label);
            }).join('; ') + '.';
          }
          if (spec.modifier && modifierChecked && spec.modifier.appendPrompt) {
            finalPrompt += spec.modifier.appendPrompt;
          }
          if (dispatchPromptToLibreChat(finalPrompt)) {
            submittedText = 'Sent to assistant';
            draw();
          }
        };
      }
    }

    draw();
  }

  // ─── Live Chatbox Variable Humanizer (React-Safe) ─────────────────────────
  function humanizeChatBubbles(root) {
    var codeEls = root.querySelectorAll('.markdown code, .prose code, [class*="message"] code');
    codeEls.forEach(function (el) {
      if (el.closest('#rf-admin-stage') || el.closest('#ac-drawer') || el.closest('pre')) return;
      var txt = el.textContent || '';
      if (!txt || txt.length > 64) return;
      var replaced = replaceInternalTokens(txt);
      if (replaced !== txt) {
        el.textContent = replaced;
      }
    });

    var containers = root.querySelectorAll('.markdown p, .markdown li, .markdown td, .markdown th, .prose p, .prose li');
    var fastCheckRe = /_|Mean Luminance|Contrast StdDev|Sharpness Index|\b(FAIR|GOOD|POOR|EXCELLENT|MODERATE)\b|\b(arsip|konservasi|seputar|setelah)\b/i;
    containers.forEach(function (el) {
      if (el.closest('#rf-admin-stage') || el.closest('#ac-drawer') || el.closest('.a2ui-surface') || el.closest('.arkib-flow-card')) return;
      var walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT, null);
      var node;
      while ((node = walker.nextNode())) {
        if (node.parentElement && node.parentElement.closest('pre')) continue;
        var val = node.nodeValue || '';
        if (!val || !fastCheckRe.test(val)) continue;
        var next = replaceInternalTokens(val);
        if (next !== val) {
          node.nodeValue = next;
        }
      }
    });

    // Auto-arrange Before & After image pairs side-by-side right inside chat
    upgradeBeforeAfterImagesInChat(root);

    // Auto-convert Before/After nested bullet lists into a clean Comparison Table
    upgradeBeforeAfterListsToTables(root);

    // Also render any explicit fenced ```a2ui JSON blocks emitted by the agent
    root.querySelectorAll('pre code.language-a2ui:not([data-a2ui-parsed="1"])').forEach(function (codeEl) {
      if (codeEl.closest('#rf-admin-stage') || codeEl.closest('#ac-drawer')) return;
      var pre = codeEl.closest('pre');
      if (!pre || !pre.parentNode) return;
      try {
        var parsedSpec = JSON.parse(codeEl.textContent || '{}');
        if (parsedSpec && parsedSpec.choicePicker) {
          codeEl.setAttribute('data-a2ui-parsed', '1');
          pre.classList.add('arkib-raw-tool-hidden');
          var host = document.createElement('div');
          host.className = 'a2ui-surface';
          pre.parentNode.insertBefore(host, pre);
          renderA2UISurface(host, parsedSpec);
        }
      } catch (_) {}
    });
  }

  function parseNestedMetricList(liEl) {
    var rows = [];
    var subLis = liEl.querySelectorAll(':scope > ul > li, :scope > ol > li');
    if (subLis.length) {
      subLis.forEach(function (sub) {
        var txt = replaceInternalTokens((sub.textContent || '').trim());
        var idx = txt.indexOf(':');
        if (idx > 0 && idx < 40) {
          rows.push([txt.slice(0, idx).trim(), txt.slice(idx + 1).trim()]);
        } else if (txt) {
          rows.push(['Detail', txt]);
        }
      });
    } else {
      var full = replaceInternalTokens((liEl.textContent || '').trim());
      var firstColon = full.indexOf(':');
      var body = firstColon !== -1 ? full.slice(firstColon + 1).trim() : full;
      if (body) rows.push(['Summary', body]);
    }
    return rows;
  }

  function openChatImageLightbox(url, title, subtitle, downloadName, isMalay) {
    var dlName = downloadName || (isMalay ? 'ArkibVision_Imej.jpg' : 'ArkibVision_Image.jpg');
    var dlLabel = isMalay ? 'Muat Turun Imej' : 'Download Image';
    var closeLabel = isMalay ? 'Tutup' : 'Close';
    var srcLabel = isMalay ? 'Sumber' : 'Source';
    var srcDesc = isMalay ? 'Dijana oleh saluran pemuliharaan ArkibVision.' : 'Generated by ArkibVision archival pipeline.';
    var v = document.createElement('div');
    v.className = 'rf-viewer';
    v.innerHTML =
      '<div class="rf-viewer-dialog">' +
      '<div class="rf-viewer-stage"><img src="' + escHtml(url) + '" alt="' + escHtml(title) + '"/></div>' +
      '<aside class="rf-viewer-side">' +
      '<div class="rf-viewer-head"><div><h3 class="rf-viewer-title">' + escHtml(title) + '</h3><div class="rf-viewer-sub">' + escHtml(subtitle || (isMalay ? 'Imej Arkib' : 'Archival Image')) + '</div></div>' +
      '<button type="button" class="rf-viewer-close" id="a2ui-ba-x" aria-label="' + closeLabel + '">×</button></div>' +
      '<div class="rf-viewer-body"><div class="rf-viewer-desc-box"><span class="rf-viewer-lbl">' + srcLabel + '</span><p class="rf-viewer-desc">' + srcDesc + '</p></div></div>' +
      '<div class="rf-viewer-foot"><a class="rf-viewer-link" href="' + escHtml(url) + '" download="' + escHtml(dlName) + '" target="_blank" rel="noopener">' + dlLabel + ' (' + escHtml(dlName) + ')</a><button type="button" class="rf-btn rf-btn-sm" id="a2ui-ba-c">' + closeLabel + '</button></div>' +
      '</aside></div>';
    var closeFn = function () { v.remove(); };
    v.onclick = function (e) { if (e.target === v) closeFn(); };
    v.querySelector('#a2ui-ba-x').onclick = closeFn;
    v.querySelector('#a2ui-ba-c').onclick = closeFn;
    document.body.appendChild(v);
  }

  function upgradeBeforeAfterImagesInChat(root) {
    root.querySelectorAll('.agent-turn .markdown.prose.message-content').forEach(function (md) {
      if (md.closest('#rf-admin-stage') || md.closest('#ac-drawer') || md.closest('[data-arkib-compare-rendered="1"]')) return;
      if (md.classList.contains('result-streaming') || md.classList.contains('submitting')) return;
      if (md.querySelector('[data-a2ui-ba-grid="1"]')) return;

      var imgs = Array.prototype.slice.call(md.querySelectorAll('img[src]')).filter(function (img) {
        return !img.closest('.a2ui-ba-grid, [data-arkib-compare-rendered="1"], .arkib-q-results-stack, .arkib-q-action-result, .arkib-zerof-action-result') && !img.getAttribute('data-a2ui-ba-done');
      });
      if (imgs.length < 2) return;

      var beforeImg = null;
      var afterImg = null;
      imgs.forEach(function (img) {
        var src = img.getAttribute('src') || '';
        var alt = img.getAttribute('alt') || '';
        if (!beforeImg && (/_before_/i.test(src) || /\b(before|sebelum|original|asal)\b/i.test(alt))) {
          beforeImg = img;
        } else if (!afterImg && (/_enhanced_/i.test(src) || /\b(after|selepas|setelah|enhanced|restored|upscaled|dipulih)\b/i.test(alt))) {
          afterImg = img;
        }
      });
      if (!beforeImg || !afterImg || beforeImg === afterImg) return;

      var bSrc = beforeImg.getAttribute('src') || '';
      var aSrc = afterImg.getAttribute('src') || '';
      if (!bSrc || !aSrc || bSrc === aSrc) return;

      var bAlt = replaceInternalTokens((beforeImg.getAttribute('alt') || '').trim());
      var aAlt = replaceInternalTokens((afterImg.getAttribute('alt') || '').trim());
      var mdFullTxt = (md.textContent || '').trim();
      var isMalay = /\b(sebelum|selepas|asal|dipulih|dipertingkat|pemulihan imej|jenis imej)\b/i.test(bAlt + ' ' + aAlt + ' ' + mdFullTxt);
      var is4xSr = /ai_upscale_4x|4x|4×/i.test(mdFullTxt + ' ' + aSrc);
      var bLabel = isMalay ? 'Sebelum · Asal' : 'Before · Original';
      var aLabel = isMalay ? 'Selepas · Dipertingkat' : 'After · Enhanced';
      var bTag = isMalay ? 'Asal' : 'Original';
      var aTag = isMalay ? 'Dipertingkat' : 'Enhanced';
      var bDlName = isMalay ? 'ArkibVision_Asal.jpg' : 'ArkibVision_Original.jpg';
      var aDlName = is4xSr
        ? (isMalay ? 'ArkibVision_Dipertingkat_4x.jpg' : 'ArkibVision_Enhanced_4x.jpg')
        : (isMalay ? 'ArkibVision_Dipulihara.jpg' : 'ArkibVision_Enhanced.jpg');

      beforeImg.setAttribute('data-a2ui-ba-done', '1');
      afterImg.setAttribute('data-a2ui-ba-done', '1');

      function hideImgHost(img) {
        var p = img.closest('p');
        if (p && p.parentNode === md) {
          var cloneTxt = (p.textContent || '').trim();
          if (!cloneTxt || cloneTxt.length < 60) {
            p.classList.add('arkib-raw-tool-hidden');
            return p;
          }
        }
        img.classList.add('arkib-raw-tool-hidden');
        return img.closest('p') || img;
      }

      var bHost = hideImgHost(beforeImg);
      hideImgHost(afterImg);

      var grid = document.createElement('div');
      grid.className = 'a2ui-ba-grid';
      grid.setAttribute('data-a2ui-ba-grid', '1');
      grid.innerHTML =
        '<div class="a2ui-ba-card">' +
        '<div class="a2ui-ba-head"><span>' + escHtml(bLabel) + '</span><span class="a2ui-ba-tag">' + escHtml(bTag) + '</span></div>' +
        '<div class="a2ui-ba-stage"><img src="' + escHtml(bSrc) + '" alt="' + escHtml(bLabel) + '" data-ba-role="before"/></div>' +
        '</div>' +
        '<div class="a2ui-ba-card">' +
        '<div class="a2ui-ba-head"><span>' + escHtml(aLabel) + '</span><span class="a2ui-ba-tag is-after">' + escHtml(aTag) + '</span></div>' +
        '<div class="a2ui-ba-stage"><img src="' + escHtml(aSrc) + '" alt="' + escHtml(aLabel) + '" data-ba-role="after"/></div>' +
        '</div>';

      grid.querySelector('[data-ba-role="before"]').onclick = function () {
        openChatImageLightbox(bSrc, bLabel, isMalay ? 'Sebelum · Imej Asal' : 'Before · Original Input', bDlName, isMalay);
      };
      grid.querySelector('[data-ba-role="after"]').onclick = function () {
        openChatImageLightbox(aSrc, aLabel, isMalay ? 'Selepas · Hasil Pemulihan ArkibVision' : 'After · Archival Conservation Output', aDlName, isMalay);
      };

      if (bHost && bHost.parentNode) {
        bHost.parentNode.insertBefore(grid, bHost);
      } else {
        md.insertBefore(grid, md.firstChild);
      }

      // Deterministic Scene-Text Signboard ROI + Extracted Jawi/Rumi Card right below Before/After grid
      if (md.getAttribute('data-a2ui-roi-checked') !== '1') {
        var cmpAnchor = md.querySelector('a[href*="#arkib-canvas:compare:"]');
        var cmpHref = cmpAnchor ? (cmpAnchor.getAttribute('href') || '') : '';
        var mSid = cmpHref.match(/#arkib-canvas:compare:([a-zA-Z0-9_-]+)/);
        if (mSid && mSid[1]) {
          md.setAttribute('data-a2ui-roi-checked', '1');
          fetch(CHAT_API_ORIGIN + '/canvas/api/session/compare/' + encodeURIComponent(mSid[1]), { credentials: 'include' })
            .then(function (r) { return r.ok ? r.json() : null; })
            .then(function (d) {
              if (!d) return;
              // Hide any duplicate raw signboard ROI markdown image rendered below the card
              md.querySelectorAll('img[src*="signboard_roi"]').forEach(function (dup) {
                if (dup.closest('[data-a2ui-signboard-card="1"]')) return;
                var p = dup.closest('p');
                if (p && (p.textContent || '').trim().length < 40) p.classList.add('arkib-raw-tool-hidden');
                else dup.classList.add('arkib-raw-tool-hidden');
              });

              var insertAfterEl = grid;
              if (d.signboard_roi_image_url && !md.querySelector('[data-a2ui-signboard-card="1"]')) {
                var jawiTxt = String(d.signboard_extracted_jawi || '').trim();
                var rumiTxt = String(d.signboard_extracted_rumi || '').trim();
                var biRepairs = (d.signboard_bilingual_check && Number(d.signboard_bilingual_check.bilingual_repairs_count)) || 0;
                var roiCard = document.createElement('div');
                roiCard.className = 'a2ui-ba-card';
                roiCard.setAttribute('data-a2ui-signboard-card', '1');
                roiCard.style.margin = '10px 0';
                roiCard.innerHTML =
                  '<div class="a2ui-ba-head">' +
                  '<span>Isolated Signboard ROI · Scene Photo Preserved</span>' +
                  '<span class="a2ui-ba-tag is-after">' + (biRepairs > 0 ? ('DBP Jawi ↔ Rumi Repaired (' + biRepairs + ')') : 'Signboard ROI') + '</span>' +
                  '</div>' +
                  '<div style="display:grid;grid-template-columns:minmax(180px,1.15fr) minmax(180px,1fr);gap:14px;padding:12px;align-items:center">' +
                  '<div style="cursor:zoom-in;border-radius:8px;overflow:hidden;border:1px solid rgba(148,163,184,0.22);background:rgba(15,23,42,0.4)">' +
                  '<img src="' + escHtml(d.signboard_roi_image_url) + '" alt="Cropped Signboard ROI" data-roi-zoom="1" style="width:100%;height:auto;display:block;max-height:220px;object-fit:contain"/>' +
                  '</div>' +
                  '<div style="display:flex;flex-direction:column;gap:8px">' +
                  (jawiTxt
                    ? '<div><div style="font-size:11px;font-weight:600;opacity:0.72;margin-bottom:2px">TEKS JAWI (DIEKSTRAK &amp; DISAHKAN)</div><div dir="rtl" style="font-size:20px;font-weight:700;line-height:1.5;padding:6px 10px;border-radius:6px;background:rgba(59,130,246,0.10);border:1px solid rgba(59,130,246,0.25)">' + escHtml(jawiTxt) + '</div></div>'
                    : '') +
                  (rumiTxt
                    ? '<div><div style="font-size:11px;font-weight:600;opacity:0.72;margin-bottom:2px">TEKS RUMI / POSKOD</div><div style="font-size:14px;font-weight:600;letter-spacing:0.02em;padding:6px 10px;border-radius:6px;background:rgba(16,185,129,0.09);border:1px solid rgba(16,185,129,0.25)">' + escHtml(rumiTxt) + '</div></div>'
                    : '') +
                  '<div style="font-size:12px;opacity:0.78">Full street photo kept natural; signboard isolated &amp; polarity-checked for OCR.</div>' +
                  '</div></div>';
                var zoomImg = roiCard.querySelector('[data-roi-zoom="1"]');
                if (zoomImg) {
                  zoomImg.onclick = function () {
                    openChatImageLightbox(d.signboard_roi_image_url, 'Cropped Signboard ROI', jawiTxt || rumiTxt || 'Isolated Signboard');
                  };
                }
                if (insertAfterEl.nextSibling) insertAfterEl.parentNode.insertBefore(roiCard, insertAfterEl.nextSibling);
                else insertAfterEl.parentNode.appendChild(roiCard);
                insertAfterEl = roiCard;
              }

              // Inline Conservation & Integrity Metrics (Before -> After) card in chat
              if (!md.querySelector('[data-a2ui-metrics-card="1"]')) {
                var bm = d.before_metrics || (d.conservation && d.conservation.before) || null;
                var am = d.after_metrics || (d.conservation && d.conservation.after) || null;
                var rows = [];
                if (bm && am) {
                  if (bm.sharpness_index != null && am.sharpness_index != null) {
                    rows.push(['Sharpness (Laplacian)', Number(bm.sharpness_index).toFixed(1), Number(am.sharpness_index).toFixed(1)]);
                  }
                  if (bm.contrast_stddev != null && am.contrast_stddev != null) {
                    rows.push(['Contrast (Tonal Range)', Number(bm.contrast_stddev).toFixed(1), Number(am.contrast_stddev).toFixed(1)]);
                  }
                  if (bm.yellowing_index != null && am.yellowing_index != null) {
                    rows.push(['Yellowing / Color Cast', Number(bm.yellowing_index).toFixed(2), Number(am.yellowing_index).toFixed(2)]);
                  }
                  if (bm.width && bm.height && am.width && am.height) {
                    rows.push(['Resolution (px)', bm.width + ' × ' + bm.height, am.width + ' × ' + am.height]);
                  }
                  if (bm.quality_grade && am.quality_grade) {
                    rows.push(['Archival Quality', String(bm.quality_grade), String(am.quality_grade)]);
                  }
                }
                var shaBefore = d.before_sha256 || (d.integrity && d.integrity.before_sha256) || '';
                var shaAfter = d.after_sha256 || (d.integrity && d.integrity.after_sha256) || '';
                if (shaBefore || shaAfter) {
                  rows.push(['SHA-256 Integrity', shaBefore ? shaBefore.slice(0, 12) + '…' : 'Original intact', shaAfter ? shaAfter.slice(0, 12) + '…' : 'Visual copy verified']);
                } else {
                  rows.push(['Archival Integrity', 'Original Preserved', d.signboard_roi_image_url ? 'Scene Protected + ROI Isolated' : 'Visual Copy Verified']);
                }
                if (rows.length) {
                  var mCard = document.createElement('div');
                  mCard.className = 'a2ui-ba-card';
                  mCard.setAttribute('data-a2ui-metrics-card', '1');
                  mCard.style.margin = '10px 0';
                  mCard.innerHTML =
                    '<div class="a2ui-ba-head">' +
                    '<span>Conservation &amp; Integrity Metrics (Before → After)</span>' +
                    '<span class="a2ui-ba-tag is-after">Verified</span>' +
                    '</div>' +
                    '<div style="padding:8px 12px"><table style="width:100%;border-collapse:collapse;font-size:12.5px">' +
                    '<thead><tr style="opacity:0.7;text-align:left;border-bottom:1px solid rgba(148,163,184,0.2)">' +
                    '<th style="padding:5px 6px">Metric</th><th style="padding:5px 6px">Before</th><th style="padding:5px 6px">After</th>' +
                    '</tr></thead><tbody>' +
                    rows.map(function (r) {
                      return '<tr style="border-bottom:1px solid rgba(148,163,184,0.12)">' +
                        '<td style="padding:5px 6px;font-weight:500">' + escHtml(r[0]) + '</td>' +
                        '<td style="padding:5px 6px;opacity:0.82">' + escHtml(r[1]) + '</td>' +
                        '<td style="padding:5px 6px;font-weight:600;color:#34d399">' + escHtml(r[2]) + '</td></tr>';
                    }).join('') +
                    '</tbody></table></div>';
                  if (insertAfterEl.nextSibling) insertAfterEl.parentNode.insertBefore(mCard, insertAfterEl.nextSibling);
                  else insertAfterEl.parentNode.appendChild(mCard);
                }
              }
            })
            .catch(function () {});
        }
      }
    });
  }

  function upgradeBeforeAfterListsToTables(root) {
    root.querySelectorAll('.agent-turn .markdown.prose.message-content').forEach(function (md) {
      if (md.closest('#rf-admin-stage') || md.closest('#ac-drawer')) return;
      if (md.classList.contains('result-streaming') || md.classList.contains('submitting')) return;

      md.querySelectorAll(':scope > ul:not([data-a2ui-cmp-done="1"])').forEach(function (ul) {
        var topItems = Array.prototype.slice.call(ul.querySelectorAll(':scope > li'));
        if (topItems.length !== 2) return;
        var h0 = (topItems[0].childNodes[0] ? topItems[0].textContent : '').trim().split('\n')[0];
        var h1 = (topItems[1].childNodes[0] ? topItems[1].textContent : '').trim().split('\n')[0];
        var isBefore = /^(before|sebelum)\b/i.test(h0);
        var isAfter = /^(after|selepas|setelah)\b/i.test(h1);
        if (!isBefore || !isAfter) return;

        var bRows = parseNestedMetricList(topItems[0]);
        var aRows = parseNestedMetricList(topItems[1]);
        if (!bRows.length || !aRows.length) return;

        var order = [];
        var bMap = {};
        var aMap = {};
        bRows.forEach(function (r) {
          var k = r[0];
          if (!bMap[k]) order.push(k);
          bMap[k] = r[1];
        });
        aRows.forEach(function (r) {
          var k = r[0];
          if (!bMap[k] && !aMap[k]) order.push(k);
          aMap[k] = r[1];
        });
        if (!order.length) return;

        var beforeCol = /^sebelum/i.test(h0) ? 'Sebelum' : 'Before';
        var afterCol = /^(selepas|setelah)/i.test(h1) ? 'Selepas' : 'After';

        ul.setAttribute('data-a2ui-cmp-done', '1');
        ul.classList.add('arkib-raw-tool-hidden');

        var wrap = document.createElement('div');
        wrap.className = 'a2ui-cmp-table-wrap';
        wrap.setAttribute('data-a2ui-cmp-table', '1');
        wrap.innerHTML =
          '<table class="a2ui-cmp-table"><thead><tr>' +
          '<th>Metric</th><th>' + escHtml(beforeCol) + '</th><th>' + escHtml(afterCol) + '</th>' +
          '</tr></thead><tbody>' +
          order.map(function (k) {
            return '<tr><td>' + escHtml(k) + '</td><td>' + escHtml(bMap[k] || '—') + '</td><td>' + escHtml(aMap[k] || '—') + '</td></tr>';
          }).join('') +
          '</tbody></table>';
        if (ul.parentNode) ul.parentNode.insertBefore(wrap, ul);
      });

      // Collapse redundant Before vs After tables where every metric row is identical (Before === After)
      md.querySelectorAll('table:not([data-a2ui-eq-checked="1"])').forEach(function (tbl) {
        if (tbl.closest('.a2ui-jawi-card')) return;
        tbl.setAttribute('data-a2ui-eq-checked', '1');
        var ths = Array.prototype.slice.call(tbl.querySelectorAll('thead th')).map(function (th) {
          return (th.textContent || '').trim().toLowerCase();
        });
        if (ths.length !== 3) return;
        if (!/^(before|sebelum)\b/.test(ths[1]) || !/^(after|selepas|setelah)\b/.test(ths[2])) return;
        var rows = Array.prototype.slice.call(tbl.querySelectorAll('tbody tr'));
        if (!rows.length) return;
        var allEqual = rows.every(function (tr) {
          var tds = tr.querySelectorAll('td');
          if (tds.length !== 3) return false;
          var b = (tds[1].textContent || '').trim().toLowerCase().replace(/\s+/g, ' ');
          var a = (tds[2].textContent || '').trim().toLowerCase().replace(/\s+/g, ' ');
          return b === a;
        });
        if (!allEqual) return;
        var bodyTxt = (md.textContent || '');
        var isScene = /scene|signboard|outdoor|street|diverted|preserved/i.test(bodyTxt);
        var badge = document.createElement('div');
        badge.className = 'a2ui-jawi-pill is-ok';
        badge.style.margin = '8px 0';
        badge.textContent = isScene
          ? 'Scene Photo Detected · Original Preserved (No Destructive Filter Needed)'
          : 'Original Quality Preserved · No Destructive Filter Needed';
        var hideTarget = tbl.parentElement && tbl.parentElement.classList.contains('a2ui-cmp-table-wrap')
          ? tbl.parentElement
          : tbl;
        hideTarget.style.display = 'none';
        if (hideTarget.parentNode) hideTarget.parentNode.insertBefore(badge, hideTarget);
      });
    });
  }

  var flowStateMap = new WeakMap();
  var flowIdCounter = 0;
  var a2uiBoundMap = new WeakMap();

  function renderFlowCard(card, info, stateObj) {
    var flow = buildCombinedFlow(info.toolKeys);
    var phase = info.phase;
    var allLines = flow.steps.slice();
    var activeIdx = allLines.length;

    if (phase === 'running') {
      var visibleCount = Math.max(1, Math.min(allLines.length, stateObj.animStep));
      allLines = allLines.slice(0, visibleCount);
      activeIdx = allLines.length - 1;
    } else if (phase === 'failed') {
      allLines.push(flow.failed);
      activeIdx = allLines.length - 1;
    } else if (phase === 'cancelled') {
      allLines.push('Processing cancelled');
      activeIdx = allLines.length - 1;
    } else {
      allLines.push(flow.done);
      activeIdx = allLines.length - 1;
    }

    var collapsed = !!stateObj.collapsed;
    card.className = 'arkib-flow-card' +
      (phase === 'running' ? ' is-running' : '') +
      (collapsed ? ' is-collapsed' : '');

    var primaryKey = info.toolKeys[info.toolKeys.length - 1] || '__chat_text__';
    var etaInfo = getEstimatedInfo(primaryKey);
    var elapsedSec = stateObj.startedAt ? Math.max(0, (Date.now() - stateObj.startedAt) / 1000) : 0;

    var durHtml = '';
    var progHtml = '';
    if (phase === 'running') {
      var elRounded = Math.floor(elapsedSec);
      var etaText = elRounded > etaInfo.max
        ? (elRounded + 's · Finalizing…')
        : (elRounded + 's · ' + formatEtaRange(etaInfo));
      durHtml = '<span class="arkib-flow-dur">' + escHtml(etaText) + '</span>';
      progHtml = '<div class="arkib-flow-progress"><div class="arkib-flow-progress-fill" style="width:' + calcEtaProgress(elapsedSec, etaInfo.max) + '%"></div></div>';
    } else if (info.duration) {
      durHtml = '<span class="arkib-flow-dur">Done · ' + escHtml(info.duration) + '</span>';
    } else if (stateObj.completedSec) {
      durHtml = '<span class="arkib-flow-dur">Done · ' + stateObj.completedSec.toFixed(1) + 's</span>';
    }

    var stepsHtml = allLines.map(function (line, idx) {
      var isLast = idx === activeIdx;
      var cls = 'sh-trace-span';
      var nodeChar = '✓';
      var metaLbl = 'ok';
      if (isLast && phase === 'running') {
        cls += ' is-active is-running';
        nodeChar = '';
        metaLbl = 'running';
      } else if (isLast && phase === 'failed') {
        cls += ' is-active is-failed';
        nodeChar = '×';
        metaLbl = 'error';
      } else if (isLast) {
        cls += ' is-active';
        metaLbl = 'done';
      }
      return '<div class="' + cls + '">' +
        '<span class="sh-trace-node">' + nodeChar + '</span>' +
        '<span>' + escHtml(line) + '</span>' +
        '<span class="sh-trace-span-meta">' + metaLbl + '</span>' +
        '</div>';
    }).join('');

    var traceStatusBadge = phase === 'running'
      ? '<span class="sh-trace-badge is-run">Running</span>'
      : phase === 'failed'
        ? '<span class="sh-trace-badge is-err">Failed</span>'
        : '<span class="sh-trace-badge is-ok">Completed</span>';

    var collapsed = !!stateObj.collapsed;
    if (card.hasAttribute('data-user-collapsed')) {
      collapsed = card.getAttribute('data-user-collapsed') === '1';
      stateObj.collapsed = collapsed;
      stateObj.userToggled = true;
    }
    var thinkingLoaderHtml = '';

    card.classList.add('sh-trace-card');
    card.classList.toggle('is-collapsed', !!collapsed);
    card.innerHTML =
      renderBreadcrumbHtml(flow.breadcrumb) +
      thinkingLoaderHtml +
      '<button type="button" class="sh-trace-head" aria-expanded="' + (!collapsed) + '">' +
      '<span class="sh-trace-head-left">' +
      '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M22 12h-4l-3 9L9 3l-3 9H2"/></svg>' +
      '<span>Trace</span>' +
      '<span class="arkib-flow-chev">' + CHEV_SVG + '</span>' +
      '</span>' +
      durHtml +
      '</button>' +
      '<div class="sh-trace-spans"' + (collapsed ? ' style="display:none"' : '') + '>' + stepsHtml + '</div>' +
      progHtml;

    // Toggle is handled instantaneously via capture-phase pointerdown in __arkibCotClickBound
  }

  function syncTargetElement(targetEl, toolKeys, rawText) {
    if (!targetEl || !targetEl.parentNode) return;
    if (!toolKeys.length) return;
    var parsed = detectPhaseAndDuration(rawText);
    var info = { toolKeys: toolKeys, phase: parsed.phase, duration: parsed.duration };
    var sig = toolKeys.join(',') + '|' + info.phase + '|' + info.duration;

    var st = flowStateMap.get(targetEl);
    if (!st) {
      flowIdCounter += 1;
      var card = document.createElement('div');
      card.setAttribute('data-arkib-flow-card', String(flowIdCounter));
      st = {
        id: String(flowIdCounter),
        card: card,
        collapsed: info.phase !== 'running',
        userToggled: false,
        animStep: 1,
        startedAt: info.phase === 'running' ? Date.now() : 0,
        completedSec: 0,
        timer: null,
        lastSig: '',
        info: info
      };
      flowStateMap.set(targetEl, st);
      targetEl.classList.add('arkib-raw-tool-hidden');
      targetEl.setAttribute('data-arkib-flow-bound', st.id);
      targetEl.parentNode.insertBefore(card, targetEl);
    } else {
      if (!targetEl.classList.contains('arkib-raw-tool-hidden')) {
        targetEl.classList.add('arkib-raw-tool-hidden');
      }
      if (st.card.parentNode !== targetEl.parentNode || st.card.nextSibling !== targetEl) {
        targetEl.parentNode.insertBefore(st.card, targetEl);
      }
    }

    st.info = info;

    if (info.phase === 'running') {
      if (!st.userToggled) st.collapsed = false;
      if (!st.startedAt) st.startedAt = Date.now();
      if (!st.timer) {
        var maxSteps = buildCombinedFlow(toolKeys).steps.length;
        st.timer = setInterval(function () {
          if (!document.body.contains(targetEl) || st.info.phase !== 'running') {
            clearInterval(st.timer);
            st.timer = null;
            return;
          }
          if (st.animStep < maxSteps) {
            st.animStep += 1;
          }
          renderFlowCard(st.card, st.info, st);
        }, 650);
      }
    } else {
      if (st.startedAt && !st.completedSec) {
        st.completedSec = Math.max(0.1, (Date.now() - st.startedAt) / 1000);
        recordObservedDuration(toolKeys[toolKeys.length - 1], st.completedSec);
        if (!st.userToggled) st.collapsed = true;
      }
      if (st.timer) {
        clearInterval(st.timer);
        st.timer = null;
      }
    }

    if (st.lastSig !== sig) {
      st.lastSig = sig;
      renderFlowCard(st.card, info, st);
    }
  }

  function conversationHasImage(root) {
    if (!root) return false;
    var imgs = root.querySelectorAll('[data-testid="message-item"] img[src], .markdown img[src], .user-turn img[src]');
    for (var i = 0; i < imgs.length; i++) {
      var img = imgs[i];
      if (img.closest('#rf-admin-stage') || img.closest('#ac-drawer') || img.closest('[data-testid="nav"]')) continue;
      var src = img.getAttribute('src') || '';
      if (!src || /avatar|icon|logo/i.test(src)) continue;
      if (img.naturalWidth === 0 || img.naturalWidth > 48) return true;
    }
    return false;
  }

  function buildA2UISpecFromConversation(replyText, userPrompt, mdBody, hasChatImage) {
    var txt = String(replyText || '');
    var uPrompt = String(userPrompt || '');
    var combined = (txt + ' ' + uPrompt).toLowerCase();
    if (!txt.trim()) return null;

    // 1. Ambiguous person disambiguation (e.g. Lando Norris vs Lando Zawawi)
    var ambNames = extractAmbiguousPersonChoices(mdBody, txt);
    if (ambNames.length >= 2) {
      return buildDisambiguationSpec(ambNames);
    }

    // 1b. Image-only message where the assistant asks what the user wants to do (token-saving prompt!)
    var asksWhatToDo = /(gambar diterima|apakah tindakan|apa yang anda ingin|apa yang boleh saya bantu|what would you like to do|how would you like to proceed|please let me know what you|sila nyatakan tindakan|sila pilih tindakan)/i.test(txt);
    var userSentImageOnly = hasChatImage && uPrompt.trim().length <= 12;
    if ((asksWhatToDo && (hasChatImage || /gambar|image|photo/i.test(txt))) || (userSentImageOnly && txt.length < 260)) {
      return buildImageActionPickerSpec();
    }

    // 2. Location / Building / Heritage place search (check BEFORE image conservation so "Kawasan Pemuliharaan" never triggers image enhance!)
    if (/(lokasi|bangunan|kawasan|gedung|warisan|tempat|location|building|landmark)/i.test(uPrompt) ||
        /(butiran carian lokasi|nama bangunan\/ruang|kod lokasi|carian lokasi)/i.test(txt)) {
      return {
        surfaceId: 'location-search-followup',
        breadcrumb: ['Arkib', 'Lokasi Warisan', 'Carian Pantas'],
        title: 'Pilih Tindakan Carian Lokasi',
        subtitle: 'Senaraikan semua lokasi yang tersimpan dalam arkib atau cari mengikut nama bangunan/kawasan.',
        badge: 'Pilihan Tunggal',
        choicePicker: {
          selectionMode: 'single',
          defaultValue: 'list_locations',
          options: [
            {
              id: 'list_locations',
              label: 'Senaraikan semua lokasi arkib berdaftar',
              description: 'Paparkan semua bangunan, ruang, dan lokasi warisan yang ada dalam pangkalan data',
              prompt: 'Senaraikan semua lokasi arkib yang berdaftar dalam sistem.'
            },
            {
              id: 'search_loc_name',
              label: 'Cari lokasi mengikut nama bangunan atau kawasan',
              description: 'Taip nama tempat, bangunan, atau negeri yang ingin dicari',
              customInputPlaceholder: 'Taip nama bangunan atau kawasan (cth: Arkib Negara, Kuala Lumpur)…',
              customPromptPrefix: 'Cari maklumat lokasi arkib bagi '
            },
            {
              id: 'search_doc_related',
              label: 'Cari dokumen atau rekod berkaitan',
              description: 'Taip kata kunci untuk mencari dokumen arkib dalam simpanan',
              customInputPlaceholder: 'Taip tajuk atau kata kunci dokumen…',
              customPromptPrefix: 'Cari dokumen arkib berkaitan '
            }
          ]
        },
        primaryButton: 'Teruskan'
      };
    }

    // 3. Document / Record search (text-based, no image enhance)
    if (/(cari dokumen|rekod arkib|search document|manuskrip|surat rasmi)/i.test(uPrompt) && !hasChatImage) {
      return {
        surfaceId: 'doc-search-followup',
        breadcrumb: ['Arkib', 'Dokumen & Rekod', 'Carian Pantas'],
        title: 'Pilih Tindakan Carian Dokumen',
        subtitle: 'Senaraikan semua dokumen tersimpan atau cari mengikut kata kunci.',
        badge: 'Pilihan Tunggal',
        choicePicker: {
          selectionMode: 'single',
          defaultValue: 'list_docs',
          options: [
            {
              id: 'list_docs',
              label: 'Senaraikan semua dokumen arkib berdaftar',
              description: 'Lihat semua dokumen dan manuskrip yang disimpan dalam pangkalan data arkib',
              prompt: 'Senaraikan semua dokumen dan manuskrip arkib yang berdaftar dalam sistem.'
            },
            {
              id: 'search_doc_kw',
              label: 'Cari dokumen mengikut tajuk atau kata kunci',
              description: 'Taip kata kunci untuk menapis dokumen yang berkaitan',
              customInputPlaceholder: 'Taip kata kunci dokumen…',
              customPromptPrefix: 'Cari dokumen arkib berkaitan '
            },
            {
              id: 'open_ocr',
              label: 'Buka Workbench Jawi & Transkripsi (Arkib Canvas)',
              description: 'Semak, sunting, dan eksport transkripsi rasmi ke PDF atau DOCX',
              openCanvasMode: 'ocr'
            }
          ]
        },
        primaryButton: 'Teruskan'
      };
    }

    // 4. Image Quality / Restoration / Enhancement — handled by the context-aware shadcn Questionnaire (sh-q-inline)

    // 5. Jawi / OCR / Manuscript / Transcription (also catches collapsed "Ran 2 actions · arkib-tools" OCR turns!)
    var hasJawiChars = /[\u0600-\u06FF]/.test(txt);
    var hasOcrCanvasLink = !!(mdBody && mdBody.querySelector('a[href*="#arkib-canvas:ocr:"]'));
    var parentTurnEl = mdBody && mdBody.closest && mdBody.closest('.agent-turn');
    var hasMultiActionFold = !!(parentTurnEl && /Ran\s+\d+\s+actions.*arkib-tools/i.test(parentTurnEl.textContent || ''));
    var noProfileOrCompare = !mdBody || (!mdBody.querySelector('table') && !mdBody.querySelector('[data-a2ui-ba-grid]'));
    if (hasJawiChars || hasOcrCanvasLink ||
        /(jawi|rumi|transkripsi|manuskrip|\bocr\b|kitab|baca tulisan)/i.test(combined) ||
        (hasChatImage && hasMultiActionFold && noProfileOrCompare && txt.length >= 25)) {
      return buildA2UISpecForTools(['arkib_decode_jawi'], txt, mdBody);
    }

    // 6. Face / Identity / Profile / Photo lookup
    if (/(wajah|cam wajah|pengecaman|belum didaftar|tidak dijumpai|profil|identiti|gambar lain|gambar rujukan|face|unrecognized|not found)/i.test(combined)) {
      if (/belum didaftar|tidak dijumpai|not found|unrecognized|tiada padanan|no match/i.test(txt)) {
        return buildA2UISpecForTools(['arkib_identify_faces'], txt, mdBody);
      }
      return buildA2UISpecForTools(['arkib_search_identity'], txt, mdBody);
    }

    // 7. Authenticity / Forgery / Tampering (only if image present or explicitly asked)
    if ((hasChatImage || /(ketulenan|palsu|suntingan|manipulasi|forensik|watermark|authentic|tamper|forgery)/i.test(uPrompt)) &&
        /(ketulenan|palsu|suntingan|manipulasi|forensik|watermark|authentic|tamper|forgery)/i.test(combined)) {
      return buildA2UISpecForTools(['arkib_detect_authenticity'], txt, mdBody);
    }

    // 8. Do NOT force unrelated image-enhance cards on ordinary text replies
    return null;
  }

  function syncLatestA2UISurface(root, latestCompleted) {
    // Always evaluate the LATEST assistant turn so plain replies AND tool replies both show smart suggestions
    var turns = Array.prototype.slice.call(root.querySelectorAll('.agent-turn')).filter(function (el) {
      return !el.closest('#rf-admin-stage') && !el.closest('#ac-drawer');
    });
    var lastTurn = turns.length ? turns[turns.length - 1] : null;
    var lastMd = lastTurn ? lastTurn.querySelector('.markdown.prose.message-content, .markdown, .prose') : null;
    var lastStreaming = !!(lastMd && (lastMd.classList.contains('result-streaming') || lastMd.classList.contains('submitting')));
    var stopBtnLive = !!root.querySelector('button[data-testid="composer-stop-button"], button[aria-label="Stop generating"]');

    var ownerId = '';
    var anchorParent = null;
    var mdBody = null;
    var spec = null;

    if (lastTurn && lastMd && !lastStreaming && !stopBtnLive && !etaState.generating && lastTurn.getAttribute('data-arkib-cancelled') !== '1') {
      var lastText = (lastMd.textContent || '').trim();
      if (lastText.length > 0) {
        // 1. Check if this latest turn itself ran an ArkibVision MCP tool
        var turnBound = lastTurn.querySelector('[data-arkib-flow-bound]');
        var turnFlowSt = turnBound && flowStateMap.get(turnBound);
        if (turnFlowSt && turnFlowSt.info && turnFlowSt.info.phase === 'done' && turnFlowSt.info.toolKeys && turnFlowSt.info.toolKeys.length) {
          spec = buildA2UISpecForTools(turnFlowSt.info.toolKeys, lastText, lastMd);
        }
        // 2. Fallback: smart intent detection on reply + user prompt (covers plain-text replies accurately)
        if (!spec) {
          var prevUserPrompt = findPrecedingUserPrompt(lastTurn);
          spec = buildA2UISpecFromConversation(lastText, prevUserPrompt, lastMd, conversationHasImage(root));
        }
        if (spec) {
          mdBody = lastMd;
          anchorParent = lastMd.parentNode;
          ownerId = 'turn_' + turns.length + ':' + (spec.surfaceId || 's');
        }
      }
    }

    // Only keep the active surface on the latest completed turn
    root.querySelectorAll('[data-a2ui-auto="1"]').forEach(function (el) {
      if (!ownerId || el.getAttribute('data-a2ui-owner') !== ownerId) {
        el.remove();
      }
    });
    if (!spec || !ownerId || !anchorParent) return;

    var existing = anchorParent.querySelector('[data-a2ui-auto="1"][data-a2ui-owner="' + ownerId + '"]');
    if (existing) return;

    var host = document.createElement('div');
    host.className = 'a2ui-surface';
    host.setAttribute('data-a2ui-auto', '1');
    host.setAttribute('data-a2ui-owner', ownerId);
    if (mdBody && mdBody.nextSibling) {
      anchorParent.insertBefore(host, mdBody.nextSibling);
    } else {
      anchorParent.appendChild(host);
    }
    renderA2UISurface(host, spec);
  }

  function scanPipelineFlows() {
    var root = document.getElementById('root');
    if (!root) return;

    // 1. Clean up orphaned flow cards whose bound React target was unmounted
    root.querySelectorAll('[data-arkib-flow-card]').forEach(function (card) {
      var id = card.getAttribute('data-arkib-flow-card');
      if (!root.querySelector('[data-arkib-flow-bound="' + id + '"]')) {
        card.remove();
      }
    });

    var latestCompleted = null;

    // 2. Enhance grouped multi-tool folds ([data-fold-root])
    var handledCalls = new WeakSet();
    root.querySelectorAll('[data-fold-root]').forEach(function (foldEl) {
      if (foldEl.closest('#rf-admin-stage') || foldEl.closest('#ac-drawer')) return;
      var childCalls = foldEl.querySelectorAll('[data-testid="tool-call"]');
      var combinedText = foldEl.textContent || '';
      childCalls.forEach(function (c) { handledCalls.add(c); });
      var keys = extractToolKeysFromText(combinedText);
      if (keys.length) {
        syncTargetElement(foldEl, keys, combinedText);
        var st = flowStateMap.get(foldEl);
        if (st && st.info && st.info.phase === 'done') {
          latestCompleted = { id: st.id, el: foldEl, toolKeys: keys };
        }
      }
    });

    // 3. Enhance standalone tool calls ([data-testid="tool-call"])
    root.querySelectorAll('[data-testid="tool-call"]').forEach(function (callEl) {
      if (handledCalls.has(callEl)) return;
      if (callEl.closest('#rf-admin-stage') || callEl.closest('#ac-drawer') || callEl.closest('[data-fold-root]')) return;
      var txt = callEl.textContent || '';
      var keys = extractToolKeysFromText(txt);
      if (keys.length) {
        syncTargetElement(callEl, keys, txt);
        var st = flowStateMap.get(callEl);
        if (st && st.info && st.info.phase === 'done') {
          latestCompleted = { id: st.id, el: callEl, toolKeys: keys };
        }
      }
    });

    // 4. Handle any cancelled tool calls / user-stopped turns with clear explanation & recovery
    syncCancelledTurns(root);

    // 5. Humanize any leaked internal variables/constants inside assistant chat prose
    humanizeChatBubbles(root);

    // 6. Attach interactive A2UI follow-up surface (Radio / Checkbox) to latest completed turn
    syncLatestA2UISurface(root, latestCompleted);

    // 7. Sync live Estimated Reply Duration bar, Quick Action Dock & Sidebar/Live Status Notifications
    syncReplyEtaBar(root);
    syncQuickActionDock(root);
    syncSidebarAndBackgroundStatus(root);

    // 8. Sync A2UI Turn Status + Estimate Time headers & File Attachment rows on all .agent-turn blocks
    syncAgentTurnHeaders(root);
    syncA2UIFileAttachments(root);
  }

  // ─── A2UI Turn Status + Estimate Time Header on Every AI Reply ────────────
  var turnMetaMap = new WeakMap();

  var TURN_TITLES = {
    arkib_translate_dbp: ['Menterjemah teks (DBP)…', 'Terjemahan Bahasa Melayu (DBP) siap'],
    arkib_choose_image_action: ['Menyediakan pilihan tindakan gambar…', 'Pilihan tindakan gambar sedia'],
    arkib_enhance_image: ['Restoring archival image…', 'Restored archival image'],
    arkib_decode_jawi: ['Decoding Jawi manuscript…', 'Decoded Jawi manuscript'],
    arkib_ocr_document: ['Transcribing archival document…', 'Transcribed archival document'],
    arkib_identify_faces: ['Verifying face identity…', 'Verified face identity'],
    arkib_detect_faces: ['Detecting faces in photo…', 'Detected faces in photo'],
    arkib_search_identity: ['Retrieving identity profile…', 'Retrieved identity profile'],
    arkib_list_identities: ['Loading identity directory…', 'Loaded identity directory'],
    arkib_analyze_image: ['Analyzing archival image…', 'Analyzed archival image'],
    arkib_assess_conservation: ['Assessing image condition…', 'Assessed image condition'],
    arkib_detect_authenticity: ['Inspecting image authenticity…', 'Completed authenticity inspection'],
    arkib_compare_before_after: ['Comparing archival versions…', 'Prepared before & after comparison'],
    arkib_search_documents: ['Searching archival documents…', 'Retrieved archival documents'],
    arkib_summarize_document: ['Drafting document summary…', 'Prepared archival summary'],
    arkib_search_locations: ['Searching heritage locations…', 'Retrieved location details'],
    arkib_system_health: ['Checking archive system health…', 'Prepared system health report'],
    arkib_verify_integrity: ['Verifying archive checksums…', 'Verified archive integrity']
  };

  function getTurnToolInfo(turnEl) {
    var bound = turnEl.querySelector('[data-arkib-flow-bound]');
    var st = bound && flowStateMap.get(bound);
    if (st && st.info && st.info.toolKeys && st.info.toolKeys.length) {
      return { key: st.info.toolKeys[st.info.toolKeys.length - 1], flowState: st };
    }
    return { key: etaState.etaKey || '__chat_text__', flowState: null };
  }

  function syncAgentTurnHeaders(root) {
    var turns = Array.prototype.slice.call(root.querySelectorAll('.agent-turn')).filter(function (el) {
      return !el.closest('#rf-admin-stage') && !el.closest('#ac-drawer');
    });
    if (!turns.length) return;
    var lastTurn = turns[turns.length - 1];

    turns.forEach(function (turnEl) {
      var md = turnEl.querySelector('.markdown.prose.message-content');
      var hasFlow = !!turnEl.querySelector('.arkib-flow-card:not(.arkib-raw-tool-hidden)');
      var isStreaming = !!(md && (md.classList.contains('result-streaming') || md.classList.contains('submitting')));
      var stopBtnLive = !!root.querySelector('button[data-testid="composer-stop-button"], button[aria-label="Stop generating"]');
      var isRunning = isStreaming || !!turnEl.querySelector('.arkib-flow-card.is-running') || (turnEl === lastTurn && (etaState.generating || stopBtnLive));
      var isCancelled = !isRunning && (turnEl.getAttribute('data-arkib-cancelled') === '1' || !!(turnEl.querySelector('[data-a2ui-cancel-card="1"]')));
      var hasContent = !!(md && (md.textContent || '').trim().length > 0);
      if (!hasFlow && !hasContent && !isRunning && !isCancelled) return;

      var meta = turnMetaMap.get(turnEl);
      if (!meta) {
        var hdr = document.createElement('div');
        hdr.className = 'a2ui-turn-status';
        hdr.setAttribute('data-a2ui-turn-status', '1');
        meta = {
          el: hdr,
          startedAt: isRunning ? (etaState.startedAt || Date.now()) : 0,
          finalSec: 0,
          toolKey: '__chat_text__',
          lastSig: ''
        };
        turnMetaMap.set(turnEl, meta);
      }

      // Mount right before the first flow card or message content inside the turn
      var anchor = turnEl.querySelector('[data-arkib-flow-card]') || md || turnEl.firstElementChild;
      if (anchor && anchor.parentNode && (meta.el.parentNode !== anchor.parentNode || meta.el.nextSibling !== anchor)) {
        anchor.parentNode.insertBefore(meta.el, anchor);
      }

      var tInfo = getTurnToolInfo(turnEl);
      if (tInfo.flowState) {
        meta.toolKey = tInfo.key;
      } else if (isRunning) {
        meta.toolKey = etaState.etaKey || '__chat_text__';
      }

      if (isRunning) {
        if (!meta.startedAt) meta.startedAt = etaState.startedAt || Date.now();
      } else if (meta.startedAt && !meta.finalSec) {
        meta.finalSec = Math.max(0.2, (Date.now() - meta.startedAt) / 1000);
      }

      var isEnCancel = isCancelled && (
        turnEl.getAttribute('data-arkib-cancelled-lang') === 'en' ||
        prefersEnglishCancelPrompt(findPrecedingUserPrompt(turnEl))
      );
      var pair = TURN_TITLES[meta.toolKey] || ['Preparing archival response…', 'Prepared archival response'];
      var label = isCancelled
        ? (isEnCancel ? 'Process cancelled' : 'Proses dibatalkan')
        : (isRunning ? pair[0] : pair[1]);
      var rightLabel = '';

      if (isCancelled) {
        rightLabel = isEnCancel ? 'Stopped by you' : 'Dihentikan oleh anda';
      } else if (isRunning) {
        var elSec = Math.max(0, (Date.now() - meta.startedAt) / 1000);
        var eta = getEstimatedInfo(meta.toolKey);
        var elFloor = Math.floor(elSec);
        rightLabel = elFloor > eta.max
          ? (elFloor + 's · Finalizing…')
          : (elFloor + 's · ' + formatEtaRange(eta));
      } else if (meta.finalSec > 0) {
        rightLabel = meta.finalSec < 10 ? (meta.finalSec.toFixed(1) + 's') : (Math.round(meta.finalSec) + 's');
      } else if (tInfo.flowState && tInfo.flowState.info && tInfo.flowState.info.duration) {
        rightLabel = tInfo.flowState.info.duration;
      } else {
        rightLabel = '';
      }

      var isCollapsed = !!(tInfo.flowState && tInfo.flowState.collapsed);
      // Replaced by collapsible AI Elements Chain of Thought — only show legacy bar if cancelled
      if (!isCancelled) {
        meta.el.style.display = 'none';
        return;
      }
      meta.el.style.display = '';
      var statusPillHtml = '<span class="a2ui-status-pill is-cancelled">' + (isEnCancel ? 'Cancelled' : 'Dibatalkan') + '</span>';
      var sig = label + '|' + rightLabel + '|' + isRunning + '|' + isCancelled + '|' + isCollapsed + '|' + (!!tInfo.flowState);
      if (meta.lastSig !== sig) {
        meta.lastSig = sig;
        meta.el.className = 'a2ui-turn-status' + (isCancelled ? ' is-cancelled' : '') + (isRunning ? ' is-running' : '') + (isCollapsed ? ' is-collapsed' : '');
        meta.el.innerHTML =
          '<span class="a2ui-turn-status-left">' +
          '<span class="a2ui-turn-bolt">' + BOLT_SVG + '</span>' +
          '<span>' + escHtml(label) + '</span>' +
          statusPillHtml +
          '</span>' +
          '<span class="a2ui-turn-status-right">' +
          '<span>' + escHtml(rightLabel) + '</span>' +
          (tInfo.flowState ? '<span class="a2ui-turn-chev">' + CHEV_SVG + '</span>' : '') +
          '</span>';
        meta.el.onclick = function () {
          if (tInfo.flowState) {
            tInfo.flowState.userToggled = true;
            tInfo.flowState.collapsed = !tInfo.flowState.collapsed;
            renderFlowCard(tInfo.flowState.card, tInfo.flowState.info, tInfo.flowState);
            syncAgentTurnHeaders(root);
          }
        };
      }
    });
  }

  // ─── A2UI File / Enhanced Image Attachment Rows (Preview + Download) ──────
  function syncA2UIFileAttachments(root) {
    root.querySelectorAll('.agent-turn').forEach(function (turnEl) {
      if (turnEl.closest('#rf-admin-stage') || turnEl.closest('#ac-drawer')) return;
      var md = turnEl.querySelector('.markdown.prose.message-content');
      if (!md || md.classList.contains('result-streaming') || md.classList.contains('submitting')) return;

      var items = [];
      var seenUrls = {};
      md.querySelectorAll('img[src]').forEach(function (img) {
        var src = img.getAttribute('src') || '';
        if (!src || seenUrls[src]) return;
        // Never turn inline profile portrait thumbnails into download file chips
        if (/\/(?:public|staff)\/profile-photo\/|\/admin\/profile-images\//i.test(src)) return;
        if (!/(enhanced|conservation|profile-images|location-images|document-files|8005)/i.test(src)) return;
        seenUrls[src] = true;
        var cleanName = '';
        try { cleanName = decodeURIComponent(src.split('?')[0].split('/').pop() || ''); } catch (_) {}
        var isBeforeImg = /_before_/i.test(src);
        // Skip the user's own untouched Before/Original file from download clutter
        if (isBeforeImg) return;
        var isSignRoi = /_signboard_roi_/i.test(src);
        var isOcrReady = /_ocr_ready_/i.test(src);
        var isEnh = !isSignRoi && !isOcrReady && /enhanced|conservation/i.test(src);
        var prettyBase = cleanName
          .replace(/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}__+/i, '')
          .replace(/^clipboard_\d+_/i, '')
          .replace(/^direct_\d+_\d+/i, '')
          .replace(/_(enhanced|before|signboard_roi|ocr_ready|RESTORED_VISUAL_ONLY)_[0-9a-f]{4,12}/gi, '')
          .replace(/\.[a-z0-9]{2,5}$/i, '')
          .replace(/[_\-]+/g, ' ')
          .trim();
        var isGenericBase = !prettyBase || /^(image|img|photo|upload|file|clipboard|scan|temp|output|direct|arkibvision\s+(dipulihara|dipertingkat|asal).*|\d+)$/i.test(prettyBase);
        var extLower = (cleanName.split('.').pop() || 'jpg').toLowerCase().slice(0, 4);
        var mdTxtForChip = (md.textContent || '');
        var is4xChip = /ai_upscale_4x|4x|4×/i.test(src + ' ' + mdTxtForChip);
        var friendlyDlName = isSignRoi
          ? ('ArkibVision_PapanTanda.' + extLower)
          : isOcrReady
            ? ('ArkibVision_OCR.' + extLower)
            : isEnh
              ? (is4xChip ? ('ArkibVision_Dipertingkat_4x.' + extLower) : ('ArkibVision_Dipulihara.' + extLower))
              : (isGenericBase ? ('ArkibVision_Imej.' + extLower) : (prettyBase.replace(/\s+/g, '_') + '.' + extLower));
        items.push({
          url: src,
          name: isSignRoi
            ? 'Cropped Signboard ROI'
            : isOcrReady
              ? 'OCR-Ready Inverted Crop'
              : isEnh
                ? friendlyDlName
                : (img.alt && !/enhanced archival image/i.test(img.alt) ? img.alt : (isGenericBase ? 'ArkibVision_Imej.' + extLower : prettyBase)),
          downloadName: friendlyDlName,
          ext: extLower.toUpperCase(),
          isImage: true
        });
      });

      md.querySelectorAll('a[href]').forEach(function (a) {
        var href = a.getAttribute('href') || '';
        if (!href || seenUrls[href]) return;
        if (!/(\/export\/(?:pdf|docx)|\.(?:pdf|docx)(?:\?|$))/i.test(href)) return;
        seenUrls[href] = true;
        var isPdf = /pdf/i.test(href);
        var cleanName = (a.textContent || '').trim() || (href.split('?')[0].split('/').pop() || (isPdf ? 'Archival_Report.pdf' : 'Archival_Report.docx'));
        items.push({
          url: href,
          name: cleanName,
          ext: isPdf ? 'PDF' : 'DOCX',
          isImage: false
        });
      });

      if (!items.length) return;
      var sig = items.map(function (x) { return x.url; }).join('|');
      var listEl = turnEl.querySelector('[data-a2ui-files="1"]');
      if (listEl && listEl.getAttribute('data-a2ui-files-sig') === sig) return;

      if (!listEl) {
        listEl = document.createElement('div');
        listEl.className = 'a2ui-file-list';
        listEl.setAttribute('data-a2ui-files', '1');
        if (md.nextSibling) md.parentNode.insertBefore(listEl, md.nextSibling);
        else md.parentNode.appendChild(listEl);
      }
      listEl.setAttribute('data-a2ui-files-sig', sig);
      listEl.innerHTML = items.map(function (it, idx) {
        return '<div class="a2ui-file-row">' +
          '<div class="a2ui-file-left">' +
          '<span class="a2ui-file-ico">' + FILE_SM_SVG + '</span>' +
          '<span class="a2ui-file-name" title="' + escHtml(it.name) + '">' + escHtml(it.name) + '</span>' +
          '<span class="a2ui-file-type">' + escHtml(it.ext) + '</span>' +
          '</div>' +
          '<div class="a2ui-file-actions">' +
          (!it.isImage && it.ext === 'PDF'
            ? '<button type="button" class="a2ui-file-btn" data-a2ui-prev="' + idx + '">' + EYE_SM_SVG + '<span>Preview</span></button>'
            : '') +
          '<a class="a2ui-file-btn" href="' + escHtml(it.url) + '" download="' + escHtml(it.downloadName || it.name) + '" target="_blank" rel="noopener" title="Muat Turun" aria-label="Muat Turun" style="padding:6px 8px">' + DL_SM_SVG + '</a>' +
          '</div></div>';
      }).join('');

      listEl.querySelectorAll('[data-a2ui-prev]').forEach(function (btn) {
        btn.onclick = function () {
          var it = items[Number(btn.getAttribute('data-a2ui-prev'))];
          if (!it) return;
          if (it.isImage) {
            var v = document.createElement('div');
            v.className = 'rf-viewer';
            v.innerHTML =
              '<div class="rf-viewer-dialog">' +
              '<div class="rf-viewer-stage"><img src="' + escHtml(it.url) + '" alt="' + escHtml(it.name) + '"/></div>' +
              '<aside class="rf-viewer-side">' +
              '<div class="rf-viewer-head"><div><h3 class="rf-viewer-title">' + escHtml(it.name) + '</h3><div class="rf-viewer-sub">Archival Output · ' + escHtml(it.ext) + '</div></div>' +
              '<button type="button" class="rf-viewer-close" id="a2ui-vw-x" aria-label="Close">×</button></div>' +
              '<div class="rf-viewer-body"><div class="rf-viewer-desc-box"><span class="rf-viewer-lbl">Source</span><p class="rf-viewer-desc">Generated by ArkibVision archival pipeline.</p></div></div>' +
              '<div class="rf-viewer-foot"><a class="rf-viewer-link" href="' + escHtml(it.url) + '" download target="_blank" rel="noopener">Download ' + escHtml(it.ext) + '</a><button type="button" class="rf-btn rf-btn-sm" id="a2ui-vw-c">Close</button></div>' +
              '</aside></div>';
            var closeFn = function () { v.remove(); };
            v.onclick = function (e) { if (e.target === v) closeFn(); };
            v.querySelector('#a2ui-vw-x').onclick = closeFn;
            v.querySelector('#a2ui-vw-c').onclick = closeFn;
            document.body.appendChild(v);
          } else {
            window.open(it.url, '_blank', 'noopener');
          }
        };
      });
    });
  }

  // ─── Global Live Estimated Reply Duration Bar, Cancelled UX & Quick Dock ──
  var etaState = {
    generating: false,
    startedAt: 0,
    lastSendAt: 0,
    etaKey: '__chat_text__',
    lastPrompt: '',
    lastHasFile: false,
    cancelledByUser: false,
    lastCancelledAt: 0,
    lastCancelledKey: '__chat_text__',
    lastCancelledPrompt: '',
    tickTimer: null,
    hideTimer: null,
    barEl: null,
    dockEl: null,
    dockCollapsed: (function () {
      try { return localStorage.getItem('arkib_quick_dock_collapsed') === '1'; } catch (_) { return false; }
    })(),
    lastDockSig: ''
  };

  var CANCEL_TASK_BM = {
    arkib_identify_faces: 'pengecaman wajah',
    arkib_detect_faces: 'pengesanan wajah',
    arkib_enhance_image: 'pemuliharaan dan penajaman imej',
    arkib_decode_jawi: 'transkripsi tulisan Jawi',
    arkib_ocr_document: 'pengimbasan teks dokumen (OCR)',
    arkib_assess_conservation: 'penilaian pemuliharaan imej',
    arkib_detect_authenticity: 'semakan ketulenan gambar',
    arkib_analyze_image: 'analisis imej arkib',
    arkib_compare_before_after: 'perbandingan sebelum dan selepas',
    arkib_search_identity: 'carian profil identiti',
    arkib_list_identities: 'paparan senarai identiti',
    arkib_search_documents: 'carian dokumen arkib',
    arkib_summarize_document: 'ringkasan dokumen arkib',
    arkib_search_locations: 'carian lokasi warisan',
    arkib_verify_integrity: 'semakan integriti arkib',
    __chat_image__: 'analisis gambar',
    __chat_text__: 'penjanaan jawapan arkib'
  };

  var CANCEL_TASK_EN = {
    arkib_identify_faces: 'face recognition',
    arkib_detect_faces: 'face detection',
    arkib_enhance_image: 'image restoration and enhancement',
    arkib_decode_jawi: 'Jawi transcription',
    arkib_ocr_document: 'document text scanning (OCR)',
    arkib_assess_conservation: 'image conservation assessment',
    arkib_detect_authenticity: 'image authenticity check',
    arkib_analyze_image: 'archival image analysis',
    arkib_compare_before_after: 'before-and-after comparison',
    arkib_search_identity: 'identity profile search',
    arkib_list_identities: 'identity directory listing',
    arkib_search_documents: 'archive document search',
    arkib_summarize_document: 'archive document summary',
    arkib_search_locations: 'heritage location search',
    arkib_verify_integrity: 'archive integrity check',
    __chat_image__: 'image analysis',
    __chat_text__: 'archival response generation'
  };

  function prefersEnglishCancelPrompt(prompt) {
    var t = String(prompt || '').trim();
    if (!t) return true;
    var low = t.toLowerCase();
    if (/\b(siapa|terangkan|jelaskan|huraikan|imej|gambar|foto|apakah|apa ini|ringkaskan|analisis|bahasa melayu|tulisan|kenal pasti|maklumat|cari rekod|pulihkan|tajamkan|baca|wajah|orang ini|lelaki ini|wanita ini|individu ini|semak|ini)\b/.test(low)) {
      return false;
    }
    return true;
  }

  var CANCEL_ICO_SVG = '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="10"/><line x1="15" y1="9" x2="9" y2="15"/><line x1="9" y1="9" x2="15" y2="15"/></svg>';
  var RETRY_SM_SVG = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="1 4 1 10 7 10"/><path d="M3.51 15a9 9 0 1 0 2.13-9.36L1 10"/></svg>';

  function buildCancelledCard(taskKey, retryPrompt) {
    var isEn = prefersEnglishCancelPrompt(retryPrompt);
    var taskLabel = isEn
      ? (CANCEL_TASK_EN[taskKey] || 'archival processing')
      : (CANCEL_TASK_BM[taskKey] || 'pemprosesan arkib');
    var titleText = isEn
      ? ('You cancelled the ' + taskLabel + ' process')
      : ('Anda telah membatalkan proses ' + taskLabel);
    var descText = isEn
      ? 'This process was stopped before completion. No records, profiles, or images were modified in the archive database. You can retry or choose another action below.'
      : 'Proses ini telah dihentikan sebelum selesai. Tiada rekod, profil, atau gambar yang diubah dalam pangkalan data arkib. Anda boleh cuba semula atau pilih tindakan lain di bawah.';
    var retryLabel = isEn ? 'Retry' : 'Cuba Semula';
    var pickLabel = isEn ? 'Choose Another Action' : 'Pilih Tindakan Lain';
    var card = document.createElement('div');
    card.className = 'a2ui-cancel-card';
    card.setAttribute('data-a2ui-cancel-card', '1');
    card.setAttribute('data-a2ui-cancel-lang', isEn ? 'en' : 'bm');
    card.innerHTML =
      '<div class="a2ui-cancel-head">' +
      '<span class="a2ui-cancel-ico">' + CANCEL_ICO_SVG + '</span>' +
      '<div>' +
      '<h4 class="a2ui-cancel-title">' + escHtml(titleText) + '</h4>' +
      '<p class="a2ui-cancel-desc">' + escHtml(descText) + '</p>' +
      '</div></div>' +
      '<div class="a2ui-cancel-actions">' +
      (retryPrompt
        ? '<button type="button" class="a2ui-cancel-btn is-primary" data-cancel-retry="1">' + RETRY_SM_SVG + '<span>' + escHtml(retryLabel) + '</span></button>'
        : '') +
      '<button type="button" class="a2ui-cancel-btn" data-cancel-pick="1"><span>' + escHtml(pickLabel) + '</span></button>' +
      '</div>';

    var retryBtn = card.querySelector('[data-cancel-retry]');
    if (retryBtn) {
      retryBtn.onclick = function () {
        dispatchPromptToLibreChat(retryPrompt);
      };
    }
    var pickBtn = card.querySelector('[data-cancel-pick]');
    if (pickBtn) {
      pickBtn.onclick = function () {
        etaState.dockCollapsed = false;
        try { localStorage.setItem('arkib_quick_dock_collapsed', '0'); } catch (_) {}
        etaState.lastDockSig = '';
        var rt = document.getElementById('root');
        if (rt) syncQuickActionDock(rt);
        var ta = document.getElementById('prompt-textarea');
        if (ta) ta.focus();
      };
    }
    return card;
  }

  // ─── Per-Conversation Status Registry (Persists Running / Done / Cancelled) ─
  var CHAT_STATUS_KEY = 'arkib_chat_status_v1';
  var bgRunningCache = {};
  var liveBgBannerEl = null;

  function getCurrentConvId() {
    var m = String(window.location.pathname || '').match(/\/c\/([a-zA-Z0-9_-]+)/);
    return (m && m[1] && m[1] !== 'new') ? m[1] : '';
  }

  function loadChatStatusMap() {
    try {
      var raw = localStorage.getItem(CHAT_STATUS_KEY);
      var obj = raw ? JSON.parse(raw) : {};
      return (obj && typeof obj === 'object') ? obj : {};
    } catch (_) { return {}; }
  }

  function saveChatStatusEntry(convId, patch) {
    if (!convId) return;
    try {
      var map = loadChatStatusMap();
      var prev = map[convId] || {};
      map[convId] = Object.assign({}, prev, patch, { updatedAt: Date.now() });
      var keys = Object.keys(map);
      if (keys.length > 60) {
        keys.sort(function (a, b) { return (map[a].updatedAt || 0) - (map[b].updatedAt || 0); });
        keys.slice(0, keys.length - 60).forEach(function (k) { delete map[k]; });
      }
      localStorage.setItem(CHAT_STATUS_KEY, JSON.stringify(map));
    } catch (_) {}
  }

  function getActiveChatTitle() {
    var convId = getCurrentConvId();
    if (convId) {
      var link = document.querySelector('a[href*="/c/' + convId + '"]');
      if (link) {
        var t = (link.textContent || '').replace(/(Sedang diproses|Berjalan|Selesai|Dibatalkan)/g, '').trim();
        if (t) return t;
      }
    }
    var docT = (document.title || '').replace(/\s*[-|·]\s*LibreChat.*$/i, '').trim();
    return docT || 'Sesi Arkib';
  }

  function ensureNotifStack() {
    var stack = document.getElementById('arkib-notif-stack');
    if (!stack) {
      stack = document.createElement('div');
      stack.id = 'arkib-notif-stack';
      stack.setAttribute('aria-live', 'polite');
      document.body.appendChild(stack);
    }
    return stack;
  }

  function showProcessNotification(kind, title, message, targetHref) {
    var stack = ensureNotifStack();
    var item = document.createElement('div');
    item.className = 'arkib-notif is-' + kind + (targetHref ? ' is-clickable' : '');
    var ico = kind === 'done' ? CHECK_SM_SVG : (kind === 'cancelled' ? CANCEL_ICO_SVG : CLOCK_SM_SVG);
    item.innerHTML =
      '<span class="arkib-notif-ico">' + ico + '</span>' +
      '<div class="arkib-notif-body">' +
      '<div class="arkib-notif-title">' + escHtml(title) + '</div>' +
      '<div class="arkib-notif-msg">' + escHtml(message) + '</div>' +
      '</div>' +
      '<button type="button" class="arkib-notif-close" aria-label="Tutup">×</button>';
    var closeBtn = item.querySelector('.arkib-notif-close');
    if (closeBtn) {
      closeBtn.onclick = function (e) {
        e.stopPropagation();
        item.remove();
      };
    }
    if (targetHref) {
      item.onclick = function () {
        var link = document.querySelector('a[href="' + targetHref + '"], a[href*="' + targetHref + '"]');
        if (link) link.click();
        else window.location.href = targetHref;
        item.remove();
      };
    }
    stack.appendChild(item);
    setTimeout(function () {
      if (item && item.parentNode) item.remove();
    }, kind === 'cancelled' ? 7000 : 6000);
  }

  function findPrecedingUserPrompt(turnEl) {
    var allMsgs = Array.prototype.slice.call(document.querySelectorAll('[data-testid="message-item"], .agent-turn, .user-turn'));
    var idx = allMsgs.indexOf(turnEl);
    if (idx === -1) {
      var wrap = turnEl.closest('[data-testid="message-item"]');
      if (wrap) idx = allMsgs.indexOf(wrap);
    }
    for (var i = idx - 1; i >= 0; i--) {
      var el = allMsgs[i];
      if (el.classList.contains('agent-turn') || el.querySelector('.agent-turn')) continue;
      var t = (el.textContent || '').trim();
      if (t && t.length < 2000) return t;
    }
    return '';
  }

  function syncCancelledTurns(root) {
    var turns = Array.prototype.slice.call(root.querySelectorAll('.agent-turn')).filter(function (el) {
      return !el.closest('#rf-admin-stage') && !el.closest('#ac-drawer');
    });
    if (!turns.length) return;
    var lastTurn = turns[turns.length - 1];
    var convId = getCurrentConvId();
    var statusMap = loadChatStatusMap();
    var savedConv = convId ? statusMap[convId] : null;
    var stopBtnVisible = !!root.querySelector('button[data-testid="composer-stop-button"], button[aria-label="Stop generating"]');

    turns.forEach(function (turnEl) {
      var md = turnEl.querySelector('.markdown.prose.message-content, .markdown, .prose');
      var isStreaming = !!(md && (md.classList.contains('result-streaming') || md.classList.contains('submitting')));
      var mdText = md ? (md.textContent || '').trim() : '';
      var hasMedia = !!(md && md.querySelector('img, table, pre, [data-a2ui-ba-grid]'));

      // 1. Detect any raw LibreChat "Cancelled" tool-call blocks (with or without "arkib-tools")
      var cancelledNodes = [];
      turnEl.querySelectorAll('[data-testid="tool-call"], [data-fold-root]').forEach(function (el) {
        var txt = (el.textContent || '').trim();
        if (/\bCancelled\b/i.test(txt)) {
          cancelledNodes.push(el);
        }
      });

      if (!cancelledNodes.length) {
        turnEl.querySelectorAll('div, button, span').forEach(function (el) {
          if (el.closest('[data-a2ui-cancel-card]') || el.closest('[data-arkib-flow-card]') || el.closest('[data-a2ui-turn-status]') || el.classList.contains('arkib-raw-tool-hidden')) return;
          if (el.children.length > 4) return;
          var txt = (el.textContent || '').trim();
          if (txt.length > 0 && txt.length < 90 && /^(?:×\s*)?Cancelled\b/i.test(txt)) {
            cancelledNodes.push(el);
          }
        });
      }

      // Active running / recently sent / real content -> NEVER treat as cancelled, and clear any stale cancelled state!
      var hasNonCancelledFlow = false;
      turnEl.querySelectorAll('.arkib-flow-card:not(.arkib-raw-tool-hidden)').forEach(function (fc) {
        var cid = fc.getAttribute('data-arkib-flow-card');
        var bound = cid ? turnEl.querySelector('[data-arkib-flow-bound="' + cid + '"]') : null;
        var st = bound && flowStateMap.get(bound);
        if (!st || !st.info || st.info.phase !== 'cancelled') {
          hasNonCancelledFlow = true;
        }
      });

      var isActivelyRunning = isStreaming ||
        !!turnEl.querySelector('.arkib-flow-card.is-running') ||
        (turnEl === lastTurn && (stopBtnVisible || etaState.generating || (etaState.lastSendAt > 0 && (Date.now() - etaState.lastSendAt) < 10000)));

      var turnFullText = (turnEl.textContent || '').trim();
      var hasProviderError = /The model provider could not complete this request|Connection error\.?|Something went wrong|An error occurred while processing|Request timed out|ECONNREFUSED|Failed to fetch|NetworkError|502 Bad Gateway|503 Service Unavailable|504 Gateway Timeout/i.test(turnFullText)
        || !!turnEl.querySelector('.border-red-500, .text-red-500, [role="alert"]');

      if (hasProviderError) {
        if (turnEl.getAttribute('data-arkib-cancelled') === '1') {
          turnEl.removeAttribute('data-arkib-cancelled');
          turnEl.removeAttribute('data-arkib-cancelled-lang');
        }
        turnEl.removeAttribute('data-arkib-blank-since');
        var errStaleCard = turnEl.querySelector('[data-a2ui-cancel-card="1"]');
        if (errStaleCard) errStaleCard.remove();
        return;
      }

      if (isActivelyRunning || (hasNonCancelledFlow && !cancelledNodes.length) || mdText.length >= 24 || hasMedia) {
        if (turnEl.getAttribute('data-arkib-cancelled') === '1') {
          turnEl.removeAttribute('data-arkib-cancelled');
        }
        var staleCard = turnEl.querySelector('[data-a2ui-cancel-card="1"]');
        if (staleCard) staleCard.remove();
        if (md && md.classList.contains('a2ui-empty-md-hidden') && (mdText.length > 0 || hasMedia)) {
          md.classList.remove('a2ui-empty-md-hidden');
        }
        if (turnEl === lastTurn && (mdText.length >= 24 || hasMedia) && savedConv && savedConv.status === 'cancelled') {
          saveChatStatusEntry(convId, { status: 'done' });
        }
        return;
      }

      // 2. User explicitly clicked Stop generating on this turn
      var userStoppedThisTurn = (
        turnEl === lastTurn &&
        etaState.lastCancelledAt > 0 &&
        (Date.now() - etaState.lastCancelledAt) < 15000 &&
        !stopBtnVisible &&
        !etaState.generating &&
        mdText.length < 24 &&
        !hasMedia
      );

      // 3. Previously persisted cancelled chat reopened from sidebar!
      var savedCancelledTurn = (
        turnEl === lastTurn &&
        !!(savedConv && savedConv.status === 'cancelled') &&
        !stopBtnVisible &&
        !etaState.generating &&
        mdText.length < 24 &&
        !hasMedia
      );

      // Only show the user-cancelled card when the user actually aborted/stopped the request,
      // when LibreChat rendered an explicit Cancelled tool node, or when reopening a persisted user-cancelled turn.
      if (!cancelledNodes.length && !userStoppedThisTurn && !savedCancelledTurn) {
        return;
      }

      var retryPrompt = (savedConv && savedConv.prompt) ||
        ((turnEl === lastTurn) ? (etaState.lastCancelledPrompt || etaState.lastPrompt) : '') ||
        findPrecedingUserPrompt(turnEl);
      var isEnCancel = prefersEnglishCancelPrompt(retryPrompt);
      turnEl.setAttribute('data-arkib-cancelled', '1');
      turnEl.setAttribute('data-arkib-cancelled-lang', isEnCancel ? 'en' : 'bm');

      // Hide raw "Cancelled in arkib-tools" nodes (React-safe!)
      cancelledNodes.forEach(function (el) {
        el.classList.add('arkib-raw-tool-hidden');
        var boundId = el.getAttribute('data-arkib-flow-bound');
        if (boundId) {
          var fc = turnEl.querySelector('[data-arkib-flow-card="' + boundId + '"]');
          if (fc) fc.classList.add('arkib-raw-tool-hidden');
        }
      });

      // Hide empty framed markdown box if it has zero text so there's no blank box above the notice card
      if (md && mdText.length === 0 && !hasMedia) {
        md.classList.add('a2ui-empty-md-hidden');
      }

      if (turnEl.querySelector('[data-a2ui-cancel-card="1"]')) return;

      var tInfo = getTurnToolInfo(turnEl);
      var taskKey = (tInfo && tInfo.key && tInfo.key !== '__chat_text__')
        ? tInfo.key
        : ((savedConv && savedConv.taskKey) || etaState.lastCancelledKey || etaState.etaKey || '__chat_text__');
      var cancelCard = buildCancelledCard(taskKey, retryPrompt);

      // Persist cancelled state for this conversation so revisiting it later is NEVER blank!
      if (convId && turnEl === lastTurn) {
        saveChatStatusEntry(convId, {
          status: 'cancelled',
          title: getActiveChatTitle(),
          taskKey: taskKey,
          prompt: retryPrompt
        });
      }

      // Mount directly into a visible slot inside the turn (NEVER inside a hidden/collapsed parent)
      if (md && md.parentNode) {
        md.parentNode.insertBefore(cancelCard, md.nextSibling);
      } else {
        var hdr = turnEl.querySelector('[data-a2ui-turn-status="1"]');
        if (hdr && hdr.parentNode) hdr.parentNode.insertBefore(cancelCard, hdr.nextSibling);
        else turnEl.appendChild(cancelCard);
      }
    });
  }

  function syncSidebarAndBackgroundStatus(root) {
    var statusMap = loadChatStatusMap();
    var currentConvId = getCurrentConvId();
    var nowRunning = {};

    // Scan LibreChat sidebar conversation links
    var links = root.querySelectorAll('a[href*="/c/"]');
    links.forEach(function (a) {
      if (a.closest('#rf-admin-stage') || a.closest('#ac-drawer')) return;
      var href = a.getAttribute('href') || '';
      var m = href.match(/\/c\/([a-zA-Z0-9_-]+)/);
      if (!m || !m[1] || m[1] === 'new') return;
      var cid = m[1];

      // Detect if LibreChat marks this sidebar item as running (spinner SVG or under "Running" group)
      var hasSpinner = !!a.querySelector('svg.animate-spin, [class*="animate-spin"], circle[stroke-dasharray], [data-testid*="running"]');
      var groupEl = a.closest('div[role="group"], section, ul') || a.parentElement;
      var inRunningSection = false;
      var cursor = groupEl;
      for (var d = 0; d < 4 && cursor; d++) {
        var prev = cursor.previousElementSibling;
        if (prev && /^\s*Running\b/i.test(prev.textContent || '')) {
          inRunningSection = true;
          break;
        }
        cursor = cursor.parentElement;
      }

      var isItemRunning = hasSpinner || inRunningSection || (cid === currentConvId && etaState.generating);
      var cleanTitle = (a.textContent || '').replace(/(Sedang diproses|Berjalan|Selesai|Dibatalkan)/g, '').trim() || 'Sesi Arkib';

      if (isItemRunning) {
        nowRunning[cid] = { title: cleanTitle, href: href };
        if (!bgRunningCache[cid]) {
          bgRunningCache[cid] = { title: cleanTitle, href: href, startedAt: Date.now() };
          saveChatStatusEntry(cid, { status: 'running', title: cleanTitle });
        }
      }

      // Decide crisp sidebar badge for this chat item
      var saved = statusMap[cid];
      var badgeKind = '';
      var badgeText = '';
      if (isItemRunning) {
        badgeKind = 'running';
        badgeText = 'Berjalan';
      } else if (saved && saved.status === 'cancelled') {
        badgeKind = 'cancelled';
        badgeText = 'Dibatalkan';
      } else if (saved && saved.status === 'done' && saved.updatedAt && (Date.now() - saved.updatedAt) < 180000) {
        badgeKind = 'done';
        badgeText = 'Selesai';
      }

      var existingBadge = a.querySelector('[data-arkib-side-badge="1"]');
      if (!badgeKind) {
        if (existingBadge) existingBadge.remove();
      } else {
        var sig = badgeKind + ':' + badgeText;
        if (!existingBadge) {
          existingBadge = document.createElement('span');
          existingBadge.setAttribute('data-arkib-side-badge', '1');
          a.appendChild(existingBadge);
        }
        if (existingBadge.getAttribute('data-badge-sig') !== sig) {
          existingBadge.setAttribute('data-badge-sig', sig);
          existingBadge.className = 'arkib-side-badge is-' + badgeKind;
          existingBadge.innerHTML = (badgeKind === 'running' ? '<span class="arkib-side-dot"></span>' : '') + '<span>' + escHtml(badgeText) + '</span>';
        }
      }
    });

    // Detect background chats that just FINISHED running while user was viewing another chat!
    Object.keys(bgRunningCache).forEach(function (cid) {
      if (!nowRunning[cid]) {
        var info = bgRunningCache[cid];
        delete bgRunningCache[cid];
        var latestSaved = loadChatStatusMap()[cid];
        if (!latestSaved || latestSaved.status !== 'cancelled') {
          var durSec = Math.max(1, Math.round((Date.now() - (info.startedAt || Date.now())) / 1000));
          saveChatStatusEntry(cid, { status: 'done', title: info.title });
        }
      }
    });

    // Show a compact floating live banner if another chat is running in the background
    var otherRunningIds = Object.keys(nowRunning).filter(function (cid) { return cid !== currentConvId; });
    if (otherRunningIds.length > 0) {
      var firstId = otherRunningIds[0];
      var first = nowRunning[firstId];
      var stack = ensureNotifStack();
      if (!liveBgBannerEl || !document.body.contains(liveBgBannerEl)) {
        liveBgBannerEl = document.createElement('div');
        liveBgBannerEl.className = 'arkib-notif is-running is-clickable';
        liveBgBannerEl.setAttribute('data-arkib-bg-live', '1');
        stack.insertBefore(liveBgBannerEl, stack.firstChild);
      }
      var bannerTitle = otherRunningIds.length === 1
        ? ('Sedang diproses · ' + first.title)
        : (otherRunningIds.length + ' chat sedang diproses');
      var bannerMsg = 'Berjalan di latar belakang. Klik untuk kembali ke chat ini.';
      var bSig = bannerTitle + '|' + first.href;
      if (liveBgBannerEl.getAttribute('data-bg-sig') !== bSig) {
        liveBgBannerEl.setAttribute('data-bg-sig', bSig);
        liveBgBannerEl.innerHTML =
          '<span class="arkib-notif-ico">' + CLOCK_SM_SVG + '</span>' +
          '<div class="arkib-notif-body">' +
          '<div class="arkib-notif-title">' + escHtml(bannerTitle) + '</div>' +
          '<div class="arkib-notif-msg">' + escHtml(bannerMsg) + '</div>' +
          '</div>';
        liveBgBannerEl.onclick = function () {
          var link = document.querySelector('a[href="' + first.href + '"], a[href*="' + first.href + '"]');
          if (link) link.click();
          else window.location.href = first.href;
        };
      }
    } else if (liveBgBannerEl) {
      liveBgBannerEl.remove();
      liveBgBannerEl = null;
    }
  }

  function captureComposerIntent() {
    var ta = document.getElementById('prompt-textarea');
    var form = ta && ta.closest && ta.closest('form');
    if (ta) etaState.lastPrompt = ta.value || ta.textContent || '';
    etaState.lastHasFile = !!(form && form.querySelector('img, [data-testid*="file"], [aria-label*="Remove" i]'));
    etaState.etaKey = inferEtaKeyFromPrompt(etaState.lastPrompt, etaState.lastHasFile);
    etaState.cancelledByUser = false;
    etaState.lastCancelledAt = 0;
    etaState.lastSendAt = Date.now();
    var cid = getCurrentConvId();
    if (cid) {
      saveChatStatusEntry(cid, { status: 'running', title: getActiveChatTitle(), taskKey: etaState.etaKey, prompt: etaState.lastPrompt });
    }
  }

  document.addEventListener('keydown', function (ev) {
    if (ev.key === 'Enter' && !ev.shiftKey && !ev.isComposing) {
      if (ev.target && ev.target.id === 'prompt-textarea') captureComposerIntent();
    }
  }, true);
  document.addEventListener('click', function (ev) {
    var stopBtn = ev.target && ev.target.closest && ev.target.closest('button[data-testid="composer-stop-button"], button[aria-label="Stop generating"]');
    if (stopBtn) {
      etaState.cancelledByUser = true;
      etaState.lastCancelledAt = Date.now();
      etaState.lastCancelledKey = etaState.etaKey || '__chat_text__';
      etaState.lastCancelledPrompt = etaState.lastPrompt || '';
      return;
    }
    var btn = ev.target && ev.target.closest && ev.target.closest('button[data-testid="send-button"]');
    if (btn && !btn.closest('#rf-admin-stage') && !btn.closest('#ac-drawer')) captureComposerIntent();
  }, true);

  function ensureEtaBar(root) {
    var ta = document.getElementById('prompt-textarea');
    var form = ta && ta.closest && ta.closest('form');
    if (!form || !form.parentNode) return null;
    if (!etaState.barEl || !document.body.contains(etaState.barEl)) {
      var bar = document.createElement('div');
      bar.className = 'arkib-eta-bar';
      bar.setAttribute('data-arkib-eta-bar', '1');
      bar.style.display = 'none';
      form.parentNode.insertBefore(bar, form);
      etaState.barEl = bar;
    } else if (etaState.barEl.parentNode !== form.parentNode || etaState.barEl.nextSibling !== form) {
      form.parentNode.insertBefore(etaState.barEl, form);
    }
    return etaState.barEl;
  }

  function renderEtaBar(mode, elapsedSec) {
    var bar = ensureEtaBar(document.getElementById('root'));
    if (bar) bar.style.display = 'none';
    return;
  }

  function _unusedRenderEtaBar(mode, elapsedSec) {
    var bar = ensureEtaBar(document.getElementById('root'));
    if (!bar) return;
    if (mode === 'hidden') {
      bar.style.display = 'none';
      return;
    }
    bar.style.display = 'flex';
    if (mode === 'cancelled') {
      var cLabel = CANCEL_TASK_BM[etaState.lastCancelledKey] || 'pemprosesan arkib';
      bar.className = 'arkib-eta-bar sh-progress-root is-cancelled';
      bar.innerHTML =
        '<div class="sh-progress-row">' +
        '<span class="sh-progress-label"><span class="arkib-eta-ico">' + CANCEL_ICO_SVG + '</span><span>Anda telah membatalkan proses ' + escHtml(cLabel) + '</span></span>' +
        '<span class="sh-progress-value">Dibatalkan</span>' +
        '</div>' +
        '<div class="sh-progress-track" role="progressbar" aria-valuenow="100" aria-valuemin="0" aria-valuemax="100">' +
        '<div class="sh-progress-indicator is-cancelled" style="width:100%"></div>' +
        '</div>';
      return;
    }
    if (mode === 'done') {
      bar.className = 'arkib-eta-bar sh-progress-root is-done';
      bar.innerHTML =
        '<div class="sh-progress-row">' +
        '<span class="sh-progress-label"><span class="arkib-eta-ico">' + CHECK_SM_SVG + '</span><span>Jawapan sedia</span></span>' +
        '<span class="sh-progress-value">100% · ' + elapsedSec.toFixed(1) + 's</span>' +
        '</div>' +
        '<div class="sh-progress-track" role="progressbar" aria-valuenow="100" aria-valuemin="0" aria-valuemax="100">' +
        '<div class="sh-progress-indicator is-done" style="width:100%"></div>' +
        '</div>';
      return;
    }
    var info = getEstimatedInfo(etaState.etaKey);
    var elRounded = Math.floor(elapsedSec);
    var pct = Math.max(4, Math.min(96, Math.round(calcEtaProgress(elapsedSec, info.max))));
    var rightTxt = elRounded > info.max
      ? (pct + '% · ' + elRounded + 's · Sedang menyiapkan…')
      : (pct + '% · ' + elRounded + 's · ' + formatEtaRange(info));
    bar.className = 'arkib-eta-bar sh-progress-root is-running';
    bar.innerHTML =
      '<div class="sh-progress-row">' +
      '<span class="sh-progress-label"><span class="arkib-eta-ico">' + CLOCK_SM_SVG + '</span><span>' + escHtml(info.label) + '</span></span>' +
      '<span class="sh-progress-value">' + escHtml(rightTxt) + '</span>' +
      '</div>' +
      '<div class="sh-progress-track" role="progressbar" aria-valuenow="' + pct + '" aria-valuemin="0" aria-valuemax="100">' +
      '<div class="sh-progress-indicator" style="width:' + pct + '%"></div>' +
      '</div>';
  }

  function syncReplyEtaBar(root) {
    var stopBtn = root.querySelector('button[data-testid="composer-stop-button"], button[aria-label="Stop generating"]');
    var isGen = !!stopBtn;

    // Refine etaKey live if a specific ArkibVision tool is actively running
    if (isGen) {
      var activeRunningCard = root.querySelector('.arkib-flow-card.is-running');
      if (activeRunningCard) {
        var cid = activeRunningCard.getAttribute('data-arkib-flow-card');
        var bound = root.querySelector('[data-arkib-flow-bound="' + cid + '"]');
        var st = bound && flowStateMap.get(bound);
        if (st && st.info && st.info.toolKeys && st.info.toolKeys.length) {
          etaState.etaKey = st.info.toolKeys[st.info.toolKeys.length - 1];
        }
      }
    }

    if (isGen && !etaState.generating) {
      etaState.generating = true;
      etaState.cancelledByUser = false;
      etaState.startedAt = Date.now();
      var startCid = getCurrentConvId();
      if (startCid) {
        saveChatStatusEntry(startCid, { status: 'running', title: getActiveChatTitle(), taskKey: etaState.etaKey, prompt: etaState.lastPrompt });
      }
      if (etaState.hideTimer) { clearTimeout(etaState.hideTimer); etaState.hideTimer = null; }
      renderEtaBar('running', 0);
      if (!etaState.tickTimer) {
        etaState.tickTimer = setInterval(function () {
          if (!etaState.generating) {
            clearInterval(etaState.tickTimer);
            etaState.tickTimer = null;
            return;
          }
          renderEtaBar('running', (Date.now() - etaState.startedAt) / 1000);
          var rt = document.getElementById('root');
          if (rt) syncAgentTurnHeaders(rt);
        }, 450);
      }
    } else if (!isGen && etaState.generating) {
      etaState.generating = false;
      if (etaState.tickTimer) { clearInterval(etaState.tickTimer); etaState.tickTimer = null; }
      var totalSec = Math.max(0.2, (Date.now() - etaState.startedAt) / 1000);
      var endCid = getCurrentConvId();
      var chatTitle = getActiveChatTitle();
      if (etaState.cancelledByUser) {
        etaState.cancelledByUser = false;
        if (endCid) {
          saveChatStatusEntry(endCid, {
            status: 'cancelled',
            title: chatTitle,
            taskKey: etaState.lastCancelledKey || etaState.etaKey,
            prompt: etaState.lastCancelledPrompt || etaState.lastPrompt
          });
        }
        renderEtaBar('cancelled', totalSec);
        var isEnToast = prefersEnglishCancelPrompt(etaState.lastCancelledPrompt || etaState.lastPrompt);
        showProcessNotification(
          'cancelled',
          (isEnToast ? 'Cancelled · ' : 'Dibatalkan · ') + chatTitle,
          isEnToast
            ? 'You cancelled this process. No archive records were modified.'
            : 'Anda telah membatalkan proses ini. Tiada rekod arkib diubah.',
          ''
        );
        etaState.hideTimer = setTimeout(function () {
          if (!etaState.generating) renderEtaBar('hidden', 0);
        }, 5500);
      } else {
        recordObservedDuration(etaState.etaKey, totalSec);
        if (endCid) {
          saveChatStatusEntry(endCid, { status: 'done', title: chatTitle });
        }
        renderEtaBar('done', totalSec);
        etaState.hideTimer = setTimeout(function () {
          if (!etaState.generating) renderEtaBar('hidden', 0);
        }, 4000);
      }
    }
  }

  // ─── Context-Aware Quick Action Dock Above Chat Composer ──────────────────
  var DOCK_ICONS = {
    spark: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 2l2.4 7.2L22 12l-7.6 2.8L12 22l-2.4-7.2L2 12l7.6-2.8z"/></svg>',
    face: '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 21v-2a4 4 0 0 0-4-4H8a4 4 0 0 0-4 4v2"/><circle cx="12" cy="7" r="4"/></svg>',
    doc: '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="8" y1="13" x2="16" y2="13"/><line x1="8" y1="17" x2="13" y2="17"/></svg>',
    wand: '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M15 4V2"/><path d="M15 16v-2"/><path d="M8 9h2"/><path d="M20 9h2"/><path d="M17.8 11.8 19 13"/><path d="M15 9h0"/><path d="M17.8 6.2 19 5"/><path d="m3 21 9-9"/><path d="M12.2 6.2 11 5"/></svg>',
    shield: '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/></svg>',
    search: '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="11" cy="11" r="8"/><line x1="21" y1="21" x2="16.65" y2="16.65"/></svg>',
    pin: '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 10c0 7-9 13-9 13s-9-6-9-13a9 9 0 0 1 18 0z"/><circle cx="12" cy="10" r="3"/></svg>',
    canvas: '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M12 3v18"/></svg>'
  };

  var QUICK_ACTIONS_IMAGE = [
    {
      id: 'img_jawi',
      icon: 'doc',
      label: 'Baca Jawi / OCR',
      title: 'Transkripsikan tulisan Jawi atau dokumen kepada Bahasa Melayu (DBP)',
      mode: 'send',
      prompt: 'Baca dan transkripsikan teks atau tulisan Jawi dalam gambar ini ke Bahasa Melayu (DBP).'
    },
    {
      id: 'img_face',
      icon: 'face',
      label: 'Cam Wajah',
      title: 'Kenal pasti individu dalam gambar daripada direktori arkib',
      mode: 'send',
      prompt: 'Kenal pasti wajah dalam gambar yang dimuat naik dan paparkan profil arkib yang sepadan.'
    },
    {
      id: 'img_enhance',
      icon: 'wand',
      label: 'Pulihara Gambar',
      title: 'Pulihkan dan tingkatkan kualiti gambar serta tunjukkan perbandingan sebelum dan selepas',
      mode: 'send',
      prompt: 'Pulihkan dan tingkatkan kualiti gambar ini serta paparkan perbandingan sebelum dan selepas.'
    },
    {
      id: 'img_auth',
      icon: 'shield',
      label: 'Semak Ketulenan',
      title: 'Semak ketulenan, tanda AI, atau tahap kerosakan gambar',
      mode: 'send',
      prompt: 'Semak ketulenan gambar ini dan analisis sebarang tanda suntingan atau kerosakan.'
    }
  ];

  var QUICK_ACTIONS_IDLE = [
    {
      id: 'idle_profile',
      icon: 'face',
      label: 'Cari Profil Individu',
      title: 'Isi draf soalan — anda cuma perlu taip nama individu',
      mode: 'prefill',
      prompt: 'Tunjukkan profil arkib untuk '
    },
    {
      id: 'idle_list',
      icon: 'search',
      label: 'Senarai Semua Identiti',
      title: 'Paparkan semua profil individu yang berdaftar dalam arkib',
      mode: 'send',
      prompt: 'Senaraikan semua profil identiti yang berdaftar dalam arkib.'
    },
    {
      id: 'idle_doc',
      icon: 'doc',
      label: 'Cari Dokumen / Rekod',
      title: 'Isi draf carian — taip tajuk atau kata kunci dokumen',
      mode: 'prefill',
      prompt: 'Cari dokumen arkib berkaitan '
    },
    {
      id: 'idle_loc',
      icon: 'pin',
      label: 'Cari Lokasi Warisan',
      title: 'Isi draf carian — taip nama tempat atau bangunan bersejarah',
      mode: 'prefill',
      prompt: 'Cari maklumat lokasi arkib '
    },
    {
      id: 'idle_integrity',
      icon: 'shield',
      label: 'Semak Integriti Arkib',
      title: 'Sahkan keutuhan SHA-256 semua fail simpanan arkib',
      mode: 'send',
      prompt: 'Semak integriti keselamatan semua fail dan rekod dalam arkib.'
    },
    {
      id: 'idle_canvas',
      icon: 'canvas',
      label: 'Buka Arkib Canvas',
      title: 'Buka ruang kerja Transkripsi Jawi, Daftar Identiti & Perbandingan',
      mode: 'canvas',
      canvasMode: 'ocr'
    }
  ];

  function ensureQuickDock(form) {
    if (!form || !form.parentNode) return null;
    if (!etaState.dockEl || !document.body.contains(etaState.dockEl)) {
      var dock = document.createElement('div');
      dock.className = 'arkib-quick-dock';
      dock.setAttribute('data-arkib-quick-dock', '1');
      form.parentNode.insertBefore(dock, etaState.barEl && etaState.barEl.parentNode === form.parentNode ? etaState.barEl : form);
      etaState.dockEl = dock;
    } else {
      var ref = (etaState.barEl && etaState.barEl.parentNode === form.parentNode) ? etaState.barEl : form;
      if (etaState.dockEl.parentNode !== form.parentNode || etaState.dockEl.nextSibling !== ref) {
        form.parentNode.insertBefore(etaState.dockEl, ref);
      }
    }
    return etaState.dockEl;
  }

  function syncQuickActionDock() {
    var existing = document.querySelector('[data-arkib-quick-dock="1"]');
    if (existing) existing.remove();
    etaState.dockEl = null;
  }

  function _unusedSyncQuickActionDock(root) {
    var ta = document.getElementById('prompt-textarea');
    var form = ta && ta.closest && ta.closest('form');
    if (!form || form.closest('#rf-admin-stage') || form.closest('#ac-drawer')) return;
    var dock = ensureQuickDock(form);
    if (!dock) return;

    // Hide cleanly while generating OR when an image is attached (shadcn Attachment + Questionnaire handles image-only sends)
    var hasAttachment = !!form.querySelector('img, [data-testid*="file"], [aria-label*="Remove" i]');
    if (etaState.generating || hasAttachment) {
      if (dock.style.display !== 'none') dock.style.display = 'none';
      return;
    }
    if (dock.style.display === 'none') dock.style.display = 'flex';

    var collapsed = etaState.dockCollapsed;
    var sig = (hasAttachment ? 'img' : 'idle') + '|' + (collapsed ? 'c' : 'o');
    if (etaState.lastDockSig === sig) return;
    etaState.lastDockSig = sig;

    var actions = hasAttachment ? QUICK_ACTIONS_IMAGE : QUICK_ACTIONS_IDLE;
    dock.className = 'arkib-quick-dock' +
      (hasAttachment ? ' is-attachment-mode' : '') +
      (collapsed ? ' is-collapsed' : '');

    var headingText = hasAttachment
      ? 'Gambar dimuat naik — pilih tindakan (1 klik):'
      : 'Cadangan Pantas Arkib (klik untuk mula):';

    dock.innerHTML =
      '<div class="arkib-quick-head">' +
      '<span class="arkib-quick-label">' + DOCK_ICONS.spark + '<span>' + escHtml(headingText) + '</span></span>' +
      '<div style="display:flex;align-items:center;gap:6px">' +
      '<button type="button" class="sh-kbd-trigger" data-sh-open-cmd="1" title="Buka Menu Arahan Arkib (Ctrl+K)"><span>Menu</span><kbd class="sh-kbd">Ctrl K</kbd></button>' +
      (!hasAttachment
        ? '<button type="button" class="arkib-quick-toggle" data-quick-toggle="1">' + (collapsed ? 'Papar' : 'Sembunyi') + '</button>'
        : '') +
      '</div>' +
      '</div>' +
      '<div class="arkib-quick-chips">' +
      actions.map(function (act) {
        return '<button type="button" class="arkib-quick-chip sh-suggestion" data-quick-id="' + escHtml(act.id) + '" title="' + escHtml(act.title) + '">' +
          (DOCK_ICONS[act.icon] || '') + '<span>' + escHtml(act.label) + '</span></button>';
      }).join('') +
      '</div>';

    var cmdBtn = dock.querySelector('[data-sh-open-cmd]');
    if (cmdBtn) {
      cmdBtn.onclick = function () {
        if (typeof window.ArkibOpenCommandMenu === 'function') window.ArkibOpenCommandMenu();
      };
    }

    var togBtn = dock.querySelector('[data-quick-toggle]');
    if (togBtn) {
      togBtn.onclick = function () {
        etaState.dockCollapsed = !etaState.dockCollapsed;
        try { localStorage.setItem('arkib_quick_dock_collapsed', etaState.dockCollapsed ? '1' : '0'); } catch (_) {}
        etaState.lastDockSig = '';
        syncQuickActionDock(root);
      };
    }

    dock.querySelectorAll('[data-quick-id]').forEach(function (btn) {
      btn.onclick = function () {
        var id = btn.getAttribute('data-quick-id');
        var act = actions.filter(function (x) { return x.id === id; })[0];
        if (!act) return;
        if (act.mode === 'canvas') {
          if (typeof window.ArkibOpenCanvas === 'function') {
            window.ArkibOpenCanvas(act.canvasMode || 'ocr', 'new', false);
          }
        } else if (act.mode === 'prefill') {
          prefillComposerPrompt(act.prompt);
        } else {
          dispatchPromptToLibreChat(act.prompt);
        }
      };
    });
  }

  var rafPending = false;
  function scheduleScan() {
    if (rafPending) return;
    rafPending = true;
    requestAnimationFrame(function () {
      rafPending = false;
      scanPipelineFlows();
    });
  }

  var flowObs = new MutationObserver(scheduleScan);
  flowObs.observe(document.documentElement, { childList: true, subtree: true, characterData: true });
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', scheduleScan);
  } else {
    scheduleScan();
  }
})();

/* ==========================================================================
 * ArkibVision shadcn/ui + shadcn AI Elements Layer (v59)
 * Implements composable shadcn/ui primitives & AI Elements patterns:
 * - Tokens (Dark/Light Zinc), Card, Badge, Button, Breadcrumb, Collapsible,
 *   Alert, Table, Progress, Separator, Kbd, Tooltip, Skeleton, Sonner Toast
 * - Command Palette (Ctrl+K / Cmd+K) using shadcn Command + Dialog
 * - AI Elements: ChainOfThought, Reasoning, Tool, Confirmation, Suggestion,
 *   Actions Toolbar, Artifact Frame, Sources & InlineCitation Strip
 * ========================================================================== */
(function initArkibShadcnAiElements() {
  if (window.__arkibShadcnInitialized) return;
  window.__arkibShadcnInitialized = true;

  var __shared = window.__arkibShared || {};
  var API_BASE = __shared.API_BASE || ('http://' + (window.location.hostname || 'localhost') + ':8005');
  var arkibAuthHeaders = __shared.arkibAuthHeaders || function (extra) { return Object.assign({}, extra || {}); };
  var DOM_SELECTORS = __shared.DOM_SELECTORS || {
    markdownMessage: '.agent-turn .markdown.prose.message-content, .markdown.prose.message-content, .markdown.prose, [data-testid="message-content"] .markdown',
    reviewTableCandidates: '.agent-turn .markdown.prose.message-content table, .markdown.prose.message-content table, .markdown.prose table',
    reviewSlot: '[data-arkib-unk-slot]',
    unkBadge: '.arkib-unk-badge',
    verifiedBadge: '.arkib-verified-badge',
    jawiReviewInput: '[data-jawi-review-input="1"]',
    composerForm: 'form',
    composerTextarea: 'textarea, [contenteditable="true"]',
    sendButton: 'button[data-testid="send-button"], button[aria-label*="Send" i]'
  };
  var hydrateJawiFeedbackFromServer = __shared.hydrateJawiFeedbackFromServer || function () {};

  var SH_CSS = [
    /* 1. shadcn/ui Theme Tokens (Light default + .dark override) */
    ':root {',
    '  --sh-bg: #ffffff; --sh-fg: #09090b;',
    '  --sh-card: #ffffff; --sh-card-fg: #09090b;',
    '  --sh-popover: #ffffff; --sh-popover-fg: #09090b;',
    '  --sh-primary: #18181b; --sh-primary-fg: #fafafa;',
    '  --sh-secondary: #f4f4f5; --sh-secondary-fg: #18181b;',
    '  --sh-muted: #f4f4f5; --sh-muted-fg: #71717a;',
    '  --sh-accent: #f4f4f5; --sh-accent-fg: #18181b;',
    '  --sh-destructive: #dc2626; --sh-destructive-fg: #fafafa;',
    '  --sh-success: #16a34a; --sh-warning: #d97706;',
    '  --sh-border: #e4e4e7; --sh-input: #e4e4e7; --sh-ring: rgba(24,24,27,.18);',
    '  --sh-radius: 0.5rem;',
    '}',
    'html.dark, .dark {',
    '  --sh-bg: #09090b; --sh-fg: #fafafa;',
    '  --sh-card: #111114; --sh-card-fg: #fafafa;',
    '  --sh-popover: #111114; --sh-popover-fg: #fafafa;',
    '  --sh-primary: #fafafa; --sh-primary-fg: #18181b;',
    '  --sh-secondary: #27272a; --sh-secondary-fg: #fafafa;',
    '  --sh-muted: #1e1e22; --sh-muted-fg: #a1a1aa;',
    '  --sh-accent: #27272a; --sh-accent-fg: #fafafa;',
    '  --sh-destructive: #ef4444; --sh-destructive-fg: #fafafa;',
    '  --sh-success: #22c55e; --sh-warning: #f59e0b;',
    '  --sh-border: #27272a; --sh-input: #27272a; --sh-ring: rgba(212,212,216,.24);',
    '}',

    /* 2. Upgrade Existing ArkibVision Cards, Tables, Alerts & Breadcrumbs to shadcn/ui */
    '.arkib-flow-card, .arkib-a2ui-card, .arkib-reply-box, .arkib-cancel-card {',
    '  background: var(--sh-card) !important;',
    '  color: var(--sh-card-fg) !important;',
    '  border: 1px solid var(--sh-border) !important;',
    '  border-radius: var(--sh-radius) !important;',
    '  box-shadow: 0 1px 2px rgba(0,0,0,.05) !important;',
    '  transition: border-color .15s ease, box-shadow .15s ease;',
    '}',
    '.arkib-flow-card:hover, .arkib-a2ui-card:hover { border-color: var(--sh-ring) !important; }',
    '.arkib-flow-crumbs { font-size: 12px !important; color: var(--sh-muted-fg) !important; }',
    '.arkib-flow-crumb.is-current { color: var(--sh-fg) !important; font-weight: 600 !important; }',
    '.arkib-quick-dock {',
    '  background: var(--sh-card) !important; border: 1px solid var(--sh-border) !important;',
    '  border-radius: var(--sh-radius) !important; padding: 8px 10px !important;',
    '}',
    '.arkib-quick-chip.sh-suggestion {',
    '  border-radius: 9999px !important; border: 1px solid var(--sh-border) !important;',
    '  background: var(--sh-secondary) !important; color: var(--sh-secondary-fg) !important;',
    '  font-size: 12px !important; font-weight: 500 !important; padding: 5px 11px !important;',
    '  transition: background .15s ease, border-color .15s ease, transform .1s ease;',
    '}',
    '.arkib-quick-chip.sh-suggestion:hover {',
    '  background: var(--sh-accent) !important; border-color: var(--sh-ring) !important; transform: translateY(-1px);',
    '}',
    '.arkib-reply-box table, #rf-admin-stage table {',
    '  width: 100%; border-collapse: collapse; font-size: 13px;',
    '  border: 1px solid var(--sh-border); border-radius: var(--sh-radius); overflow: hidden;',
    '}',
    '.arkib-reply-box thead th, #rf-admin-stage thead th {',
    '  background: var(--sh-muted) !important; color: var(--sh-muted-fg) !important;',
    '  font-size: 11px; font-weight: 600; text-transform: uppercase; letter-spacing: .04em;',
    '  padding: 8px 12px; text-align: left; border-bottom: 1px solid var(--sh-border);',
    '}',
    '.arkib-reply-box tbody td, #rf-admin-stage tbody td {',
    '  padding: 8px 12px; border-bottom: 1px solid var(--sh-border); color: var(--sh-fg);',
    '}',
    '.arkib-reply-box tbody tr:last-child td { border-bottom: none; }',
    '.arkib-reply-box tbody tr:hover { background: var(--sh-muted); }',
    '.arkib-cancel-card { border-left: 3px solid var(--sh-warning) !important; }',

    /* 3. shadcn Badge, Button, Kbd, Separator, Tooltip, Progress */
    '.sh-badge {',
    '  display: inline-flex; align-items: center; gap: 4px; border-radius: 9999px;',
    '  padding: 2px 8px; font-size: 11px; font-weight: 600; line-height: 1.4;',
    '  border: 1px solid var(--sh-border); background: var(--sh-secondary); color: var(--sh-secondary-fg);',
    '}',
    '.sh-badge.is-success { border-color: rgba(22,163,74,.35); background: rgba(22,163,74,.12); color: var(--sh-success); }',
    '.sh-badge.is-warning { border-color: rgba(217,119,6,.35); background: rgba(217,119,6,.12); color: var(--sh-warning); }',
    '.sh-badge.is-destructive { border-color: rgba(220,38,38,.35); background: rgba(220,38,38,.12); color: var(--sh-destructive); }',
    '.sh-badge.is-outline { background: transparent; color: var(--sh-muted-fg); }',
    '.sh-kbd-trigger {',
    '  display: inline-flex; align-items: center; gap: 5px; padding: 2px 7px;',
    '  font-size: 11px; font-weight: 500; border-radius: 6px; cursor: pointer;',
    '  border: 1px solid var(--sh-border); background: var(--sh-secondary); color: var(--sh-muted-fg);',
    '  transition: background .15s ease, color .15s ease;',
    '}',
    '.sh-kbd-trigger:hover { background: var(--sh-accent); color: var(--sh-fg); }',
    '.sh-kbd {',
    '  font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 10px;',
    '  padding: 1px 4px; border-radius: 4px; border: 1px solid var(--sh-border);',
    '  background: var(--sh-bg); color: var(--sh-fg);',
    '}',
    '.sh-separator { height: 1px; width: 100%; background: var(--sh-border); margin: 8px 0; }',

    /* 4. shadcn AI Elements: Actions Toolbar & Sources Collapsible */
    '.sh-ai-footer {',
    '  display: flex; flex-direction: column; gap: 8px; margin-top: 10px;',
    '  padding-top: 8px; border-top: 1px solid var(--sh-border);',
    '}',
    '.sh-ai-actions { display: flex; align-items: center; flex-wrap: wrap; gap: 4px; }',
    '.sh-action-btn {',
    '  position: relative; display: inline-flex; align-items: center; gap: 5px;',
    '  height: 28px; padding: 0 9px; border-radius: 6px; font-size: 11.5px; font-weight: 500;',
    '  border: 1px solid transparent; background: transparent; color: var(--sh-muted-fg);',
    '  cursor: pointer; transition: background .15s ease, color .15s ease, border-color .15s ease;',
    '}',
    '.sh-action-btn:hover { background: var(--sh-accent); color: var(--sh-accent-fg); border-color: var(--sh-border); }',
    '.sh-action-btn.is-active { background: var(--sh-secondary); color: var(--sh-fg); border-color: var(--sh-border); }',
    '.sh-action-btn svg { width: 13px; height: 13px; flex-shrink: 0; }',

    '.sh-sources-wrap { display: flex; flex-direction: column; gap: 6px; }',
    '.sh-sources-trigger {',
    '  display: inline-flex; align-items: center; gap: 6px; align-self: flex-start;',
    '  padding: 3px 9px; border-radius: 6px; font-size: 11.5px; font-weight: 500;',
    '  border: 1px solid var(--sh-border); background: var(--sh-muted); color: var(--sh-muted-fg);',
    '  cursor: pointer; transition: color .15s ease, border-color .15s ease;',
    '}',
    '.sh-sources-trigger:hover { color: var(--sh-fg); border-color: var(--sh-ring); }',
    '.sh-sources-list { display: none; flex-wrap: wrap; gap: 6px; padding: 4px 0 2px; }',
    '.sh-sources-list.is-open { display: flex; }',
    '.sh-citation-pill {',
    '  display: inline-flex; align-items: center; gap: 5px; padding: 3px 9px;',
    '  border-radius: 9999px; font-size: 11px; font-weight: 500;',
    '  border: 1px solid var(--sh-border); background: var(--sh-card); color: var(--sh-fg);',
    '}',

    /* 5. shadcn Sonner Toast Stack */
    '#sh-toast-stack {',
    '  position: fixed; right: 18px; bottom: 18px; z-index: 2147483600;',
    '  display: flex; flex-direction: column; gap: 8px; max-width: 340px; pointer-events: none;',
    '}',
    '.sh-toast {',
    '  pointer-events: auto; display: flex; align-items: flex-start; gap: 10px;',
    '  padding: 11px 14px; border-radius: var(--sh-radius);',
    '  background: var(--sh-popover); color: var(--sh-popover-fg);',
    '  border: 1px solid var(--sh-border); box-shadow: 0 10px 30px rgba(0,0,0,.18);',
    '  font-size: 12.5px; line-height: 1.4; animation: shToastIn .18s ease-out;',
    '}',
    '.sh-toast-title { font-weight: 600; color: var(--sh-fg); }',
    '.sh-toast-desc { font-size: 11.5px; color: var(--sh-muted-fg); margin-top: 2px; }',
    '.sh-toast-dot { width: 8px; height: 8px; border-radius: 9999px; margin-top: 5px; flex-shrink: 0; background: var(--sh-primary); }',
    '.sh-toast.is-success .sh-toast-dot { background: var(--sh-success); }',
    '.sh-toast.is-warning .sh-toast-dot { background: var(--sh-warning); }',
    '.sh-toast.is-destructive .sh-toast-dot { background: var(--sh-destructive); }',
    '@keyframes shToastIn { from { opacity: 0; transform: translateY(8px) scale(.98); } to { opacity: 1; transform: translateY(0) scale(1); } }',

    /* 6. shadcn Command Dialog (Ctrl+K) */
    '#sh-cmd-backdrop {',
    '  position: fixed; inset: 0; z-index: 2147483620; display: none;',
    '  align-items: flex-start; justify-content: center; padding-top: 12vh;',
    '  background: rgba(0,0,0,.52); backdrop-filter: blur(4px);',
    '}',
    '#sh-cmd-backdrop.is-open { display: flex; }',
    '.sh-cmd-dialog {',
    '  width: min(560px, 92vw); border-radius: 12px; overflow: hidden;',
    '  background: var(--sh-popover); color: var(--sh-popover-fg);',
    '  border: 1px solid var(--sh-border); box-shadow: 0 24px 60px rgba(0,0,0,.35);',
    '  animation: shToastIn .14s ease-out;',
    '}',
    '.sh-cmd-input-row {',
    '  display: flex; align-items: center; gap: 10px; padding: 12px 14px;',
    '  border-bottom: 1px solid var(--sh-border);',
    '}',
    '.sh-cmd-input {',
    '  flex: 1; border: none; outline: none; background: transparent;',
    '  color: var(--sh-fg); font-size: 14px;',
    '}',
    '.sh-cmd-list { max-height: 340px; overflow-y: auto; padding: 6px; }',
    '.sh-cmd-group { font-size: 11px; font-weight: 600; color: var(--sh-muted-fg); padding: 8px 10px 4px; text-transform: uppercase; letter-spacing: .04em; }',
    '.sh-cmd-item {',
    '  width: 100%; display: flex; align-items: center; justify-content: space-between; gap: 10px;',
    '  padding: 8px 10px; border-radius: 7px; border: none; background: transparent;',
    '  color: var(--sh-fg); font-size: 13px; text-align: left; cursor: pointer;',
    '}',
    '.sh-cmd-item:hover, .sh-cmd-item.is-selected { background: var(--sh-accent); color: var(--sh-accent-fg); }',
    '.sh-cmd-item-sub { font-size: 11px; color: var(--sh-muted-fg); }',
    '.sh-cmd-footer {',
    '  display: flex; align-items: center; justify-content: space-between; padding: 8px 14px;',
    '  border-top: 1px solid var(--sh-border); font-size: 11px; color: var(--sh-muted-fg); background: var(--sh-muted);',
    '}',

    /* 7. shadcn Base: Attachment Component (AttachmentGroup / Attachment / Media / Content / Actions) */
    '.sh-attachment-group { display: flex; flex-wrap: wrap; gap: 8px; margin: 6px 0; }',
    '.sh-attachment {',
    '  display: flex; align-items: center; gap: 10px; padding: 8px 10px;',
    '  border-radius: var(--sh-radius); border: 1px solid var(--sh-border);',
    '  background: var(--sh-card); color: var(--sh-card-fg); min-width: 210px; max-width: 100%;',
    '  transition: border-color .15s ease, background .15s ease;',
    '}',
    '.sh-attachment:hover { border-color: var(--sh-ring); background: var(--sh-muted); }',
    '.sh-attachment-media {',
    '  width: 38px; height: 38px; border-radius: 6px; overflow: hidden; flex-shrink: 0;',
    '  display: flex; align-items: center; justify-content: center;',
    '  background: var(--sh-muted); border: 1px solid var(--sh-border); color: var(--sh-muted-fg);',
    '}',
    '.sh-attachment-media img { width: 100%; height: 100%; object-fit: cover; display: block; }',
    '.sh-attachment-content { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 1px; }',
    '.sh-attachment-title { font-size: 12.5px; font-weight: 600; color: var(--sh-fg); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }',
    '.sh-attachment-desc { font-size: 11px; color: var(--sh-muted-fg); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }',
    '.sh-attachment-actions { display: flex; align-items: center; gap: 4px; flex-shrink: 0; }',
    '.sh-attachment-action {',
    '  display: inline-flex; align-items: center; justify-content: center; gap: 4px;',
    '  height: 28px; padding: 0 9px; border-radius: 6px; font-size: 11.5px; font-weight: 500;',
    '  border: 1px solid var(--sh-border); background: var(--sh-bg); color: var(--sh-fg);',
    '  cursor: pointer; text-decoration: none; transition: background .15s ease;',
    '}',
    '.sh-attachment-action:hover { background: var(--sh-accent); }',

    /* 8. shadcn Base: Questionnaire Component (Root / Progress / Item / Choices / Choice / Shortcut / Submit) */
    '.sh-q-root {',
    '  margin: 0 0 8px 0; padding: 14px 16px; border-radius: 10px;',
    '  border: 1px solid var(--sh-border); background: var(--sh-card); color: var(--sh-card-fg);',
    '  box-shadow: 0 8px 24px rgba(0,0,0,.14); display: flex; flex-direction: column; gap: 12px;',
    '  animation: shToastIn .15s ease-out;',
    '}',
    '.sh-q-header { display: flex; align-items: flex-start; justify-content: space-between; gap: 10px; }',
    '.sh-q-title { font-size: 13.5px; font-weight: 600; color: var(--sh-fg); margin: 0; }',
    '.sh-q-desc { font-size: 12px; color: var(--sh-muted-fg); margin: 2px 0 0; }',
    '.sh-q-choices { display: flex; flex-direction: column; gap: 6px; border: none; padding: 0; margin: 0; }',
    '.sh-q-choice {',
    '  display: flex; align-items: center; gap: 10px; width: 100%; padding: 9px 12px;',
    '  border-radius: var(--sh-radius); border: 1px solid var(--sh-border);',
    '  background: var(--sh-bg); color: var(--sh-fg); cursor: pointer; text-align: left;',
    '  transition: border-color .15s ease, background .15s ease;',
    '}',
    '.sh-q-choice:hover { background: var(--sh-muted); border-color: var(--sh-ring); }',
    '.sh-q-choice.is-selected { border-color: var(--sh-primary); background: var(--sh-muted); box-shadow: 0 0 0 1px var(--sh-primary); }',
    '.sh-q-radio {',
    '  width: 15px; height: 15px; border-radius: 9999px; flex-shrink: 0;',
    '  border: 1.5px solid var(--sh-muted-fg); display: flex; align-items: center; justify-content: center;',
    '}',
    '.sh-q-choice.is-selected .sh-q-radio { border-color: var(--sh-primary); }',
    '.sh-q-choice.is-selected .sh-q-radio::after { content: ""; width: 7px; height: 7px; border-radius: 9999px; background: var(--sh-primary); }',
    '.sh-q-choice-text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 1px; }',
    '.sh-q-choice-label { font-size: 12.5px; font-weight: 600; color: var(--sh-fg); }',
    '.sh-q-choice-sub { font-size: 11.5px; color: var(--sh-muted-fg); }',
    '.sh-q-shortcut {',
    '  font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 10.5px;',
    '  padding: 2px 6px; border-radius: 5px; border: 1px solid var(--sh-border);',
    '  background: var(--sh-muted); color: var(--sh-muted-fg); flex-shrink: 0;',
    '}',
    '.sh-q-footer { display: flex; align-items: center; justify-content: flex-end; gap: 8px; padding-top: 4px; }',
    '.sh-q-btn-cancel {',
    '  height: 32px; padding: 0 12px; border-radius: 6px; font-size: 12px; font-weight: 500;',
    '  border: 1px solid var(--sh-border); background: transparent; color: var(--sh-muted-fg); cursor: pointer;',
    '}',
    '.sh-q-btn-cancel:hover { background: var(--sh-accent); color: var(--sh-fg); }',
    '.sh-q-btn-submit {',
    '  height: 32px; padding: 0 14px; border-radius: 6px; font-size: 12px; font-weight: 600;',
    '  border: 1px solid var(--sh-primary); background: var(--sh-primary); color: var(--sh-primary-fg); cursor: pointer;',
    '}',
    '.sh-q-btn-submit:disabled { opacity: .45; cursor: not-allowed; }',

    /* 9. shadcn Base: Progress Component (Progress.Root / Label / Value / Track / Indicator) */
    '.arkib-eta-bar.sh-progress-root {',
    '  display: flex; flex-direction: column !important; align-items: stretch !important; gap: 8px !important;',
    '  width: 100% !important; max-width: 768px !important; margin: 0 auto 8px auto !important;',
    '  padding: 10px 14px !important; box-sizing: border-box !important;',
    '  border-radius: var(--sh-radius) !important; border: 1px solid var(--sh-border) !important;',
    '  background: var(--sh-card) !important; color: var(--sh-card-fg) !important;',
    '  box-shadow: 0 1px 2px rgba(0,0,0,.05) !important;',
    '}',
    '.sh-progress-row { display: flex; align-items: center; justify-content: space-between; gap: 12px; width: 100%; }',
    '.sh-progress-label { display: inline-flex; align-items: center; gap: 7px; font-size: 12.5px; font-weight: 500; color: var(--sh-fg); }',
    '.sh-progress-value { font-size: 11.5px; font-variant-numeric: tabular-nums; color: var(--sh-muted-fg); }',
    '.sh-progress-track { position: relative; width: 100%; height: 6px; border-radius: 9999px; overflow: hidden; background: var(--sh-secondary); }',
    '.sh-progress-indicator {',
    '  height: 100%; border-radius: 9999px; background: var(--sh-primary);',
    '  transition: width .35s cubic-bezier(.4,0,.2,1);',
    '}',
    '.sh-progress-indicator.is-done { background: var(--sh-success); }',
    '.sh-progress-indicator.is-cancelled { background: var(--sh-warning); }'
  ].join('\n');

  if (!document.getElementById('arkib-shadcn-ui-css')) {
    var st = document.createElement('style');
    st.id = 'arkib-shadcn-ui-css';
    st.textContent = SH_CSS;
    document.head.appendChild(st);
  }

  /* --- Sonner Toast API --- */
  function arkibShadcnToast(title, description, variant) {
    var stack = document.getElementById('sh-toast-stack');
    if (!stack) {
      stack = document.createElement('div');
      stack.id = 'sh-toast-stack';
      document.body.appendChild(stack);
    }
    var el = document.createElement('div');
    el.className = 'sh-toast' + (variant ? ' is-' + variant : '');
    el.innerHTML =
      '<span class="sh-toast-dot"></span>' +
      '<div style="flex:1;min-width:0">' +
      '<div class="sh-toast-title"></div>' +
      (description ? '<div class="sh-toast-desc"></div>' : '') +
      '</div>';
    el.querySelector('.sh-toast-title').textContent = String(title || '');
    if (description) el.querySelector('.sh-toast-desc').textContent = String(description);
    stack.appendChild(el);
    setTimeout(function () {
      el.style.opacity = '0';
      el.style.transition = 'opacity .2s ease';
      setTimeout(function () { if (el.parentNode) el.parentNode.removeChild(el); }, 220);
    }, 2800);
  }
  window.arkibShadcnToast = arkibShadcnToast;

  function shDispatchPrompt(promptText, prefillOnly) {
    var ta = document.querySelector('textarea[data-testid="text-input"]') ||
      document.getElementById('prompt-textarea') ||
      document.querySelector('form textarea:not(#rf-admin-stage textarea):not(#ac-drawer textarea)');
    if (!ta) return false;
    var setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value');
    if (setter && setter.set) setter.set.call(ta, promptText);
    else ta.value = promptText;
    ta.dispatchEvent(new Event('input', { bubbles: true }));
    ta.dispatchEvent(new Event('change', { bubbles: true }));
    ta.focus();
    if (prefillOnly) {
      var str = String(promptText || '');
      var phMatch = str.match(/\[[^\]]+\]/);
      try {
        if (phMatch && typeof phMatch.index === 'number') {
          ta.setSelectionRange(phMatch.index, phMatch.index + phMatch[0].length);
        } else {
          ta.setSelectionRange(str.length, str.length);
        }
      } catch (_) {}
      return true;
    }
    setTimeout(function () {
      var form = ta.closest && ta.closest('form');
      var btn = (form && form.querySelector('button[data-testid="send-button"]:not(:disabled), button[type="submit"]:not(:disabled)')) ||
        document.querySelector('button[data-testid="send-button"]:not(:disabled)');
      if (btn) btn.click();
    }, 60);
    return true;
  }

  /* --- shadcn Command Palette (Ctrl+K / Cmd+K) --- */
  var CMD_ITEMS = [
    { group: 'Jawi & Bahasa Melayu (DBP)', label: 'OCR & Transkripsi Jawi → Rumi (DBP)', sub: 'ms-MY · Zero-hallucination', mode: 'send', prompt: 'Baca teks Jawi dalam gambar ini dan berikan transkripsi Rumi rasmi DBP.' },
    { group: 'Jawi & Bahasa Melayu (DBP)', label: 'Terjemah ke Bahasa Melayu Rasmi (DBP)', sub: 'Anti-kebocoran Indonesia', mode: 'prefill', prompt: 'Terjemahkan ke Bahasa Melayu Malaysia rasmi DBP: ' },
    { group: 'Jawi & Bahasa Melayu (DBP)', label: 'Pulihara Manuskrip Jawi (Bacaan & OCR)', sub: 'Titik-safe · Tiada model generatif', mode: 'send', prompt: 'Enhance this Jawi manuscript for reading and OCR' },
    { group: 'Pemuliharaan & Forensik', label: 'Pulihara Wajah Potret (CodeFormer)', sub: 'Visual Copy Only · w=0.60', mode: 'send', prompt: 'Pulihara wajah dalam gambar potret ini dengan mod face_restore.' },
    { group: 'Pemuliharaan & Forensik', label: 'Tingkatkan Resolusi Gambar (AI 2× / 4×)', sub: 'Smart Router · Real-ESRGAN', mode: 'send', prompt: 'Tingkatkan kejelasan dan resolusi gambar ini (2x).' },
    { group: 'Pemuliharaan & Forensik', label: 'Semak Ketulenan & Watermark AI', sub: 'C2PA · EXIF · ELA · Copy-Move', mode: 'send', prompt: 'Semak ketulenan gambar ini dan analisis sebarang tanda suntingan atau AI.' },
    { group: 'Pemuliharaan & Forensik', label: 'Nilai Kerosakan & Cadangan Pemuliharaan', sub: 'Koyak · Pudar · Kulat · Penuaan', mode: 'send', prompt: 'Nilai tahap kerosakan, kualiti imej, dan cadangan pemuliharaan bagi gambar arkib ini.' },
    { group: 'Navigasi Arkib', label: 'Cari Profil Individu dalam Arkib', sub: 'Biometrik & Galeri', mode: 'prefill', prompt: 'Tunjukkan profil arkib untuk ' },
    { group: 'Navigasi Arkib', label: 'Cari Dokumen & Rekod Arkib', sub: 'Carian Jawi / Rumi / Inggeris', mode: 'prefill', prompt: 'Cari dokumen arkib berkaitan ' },
    { group: 'Navigasi Arkib', label: 'Semak Integriti Fail Arkib (SHA-256)', sub: 'checksum_manifest.json', mode: 'send', prompt: 'Semak integriti keselamatan semua fail dan rekod dalam arkib.' },
    { group: 'Navigasi Arkib', label: 'Buka Arkib Canvas (Jawi OCR Workbench)', sub: 'Skrin terbelah · 0 token', mode: 'canvas', canvasMode: 'ocr' },
    { group: 'Navigasi Arkib', label: 'Buka Portal Pentadbir ArkibVision', sub: '8 tab pengurusan', mode: 'admin' }
  ];

  var cmdState = { open: false, query: '', selectedIdx: 0 };

  function ensureCommandDialog() {
    var bd = document.getElementById('sh-cmd-backdrop');
    if (bd) return bd;
    bd = document.createElement('div');
    bd.id = 'sh-cmd-backdrop';
    bd.innerHTML =
      '<div class="sh-cmd-dialog" role="dialog" aria-modal="true" aria-label="Menu Arahan ArkibVision">' +
      '<div class="sh-cmd-input-row">' +
      '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/></svg>' +
      '<input type="text" class="sh-cmd-input" id="sh-cmd-input" placeholder="Taip arahan arkib, Jawi, DBP, atau carian…" autocomplete="off" />' +
      '<kbd class="sh-kbd">Esc</kbd>' +
      '</div>' +
      '<div class="sh-cmd-list" id="sh-cmd-list"></div>' +
      '<div class="sh-cmd-footer"><span>ArkibVision · BM (DBP) · Jawi · English</span><span>↑↓ Navigasi · ↵ Pilih</span></div>' +
      '</div>';
    bd.addEventListener('click', function (e) {
      if (e.target === bd) closeCommandMenu();
    });
    document.body.appendChild(bd);
    var inp = bd.querySelector('#sh-cmd-input');
    inp.addEventListener('input', function () {
      cmdState.query = inp.value;
      cmdState.selectedIdx = 0;
      renderCommandList();
    });
    inp.addEventListener('keydown', function (e) {
      var list = getFilteredCommands();
      if (e.key === 'Escape') { e.preventDefault(); closeCommandMenu(); }
      else if (e.key === 'ArrowDown') { e.preventDefault(); cmdState.selectedIdx = (cmdState.selectedIdx + 1) % Math.max(list.length, 1); renderCommandList(); }
      else if (e.key === 'ArrowUp') { e.preventDefault(); cmdState.selectedIdx = (cmdState.selectedIdx - 1 + Math.max(list.length, 1)) % Math.max(list.length, 1); renderCommandList(); }
      else if (e.key === 'Enter' && list[cmdState.selectedIdx]) { e.preventDefault(); runCommandItem(list[cmdState.selectedIdx]); }
    });
    return bd;
  }

  function getFilteredCommands() {
    var q = (cmdState.query || '').trim().toLowerCase();
    if (!q) return CMD_ITEMS;
    return CMD_ITEMS.filter(function (it) {
      return (it.label + ' ' + it.sub + ' ' + it.group).toLowerCase().indexOf(q) !== -1;
    });
  }

  function runCommandItem(item) {
    closeCommandMenu();
    if (item.mode === 'canvas') {
      if (typeof window.ArkibOpenCanvas === 'function') window.ArkibOpenCanvas(item.canvasMode || 'ocr', 'new', false);
      arkibShadcnToast('Arkib Canvas dibuka', item.label, 'success');
    } else if (item.mode === 'admin') {
      var adminBtn = document.getElementById('rf-admin-open-btn') || document.querySelector('[data-arkib-admin-btn]');
      if (adminBtn) adminBtn.click();
      else window.location.hash = '#arkib-admin';
      arkibShadcnToast('Portal Pentadbir', 'Membuka panel pengurusan ArkibVision', 'info');
    } else if (item.mode === 'prefill') {
      shDispatchPrompt(item.prompt, true);
      arkibShadcnToast('Draf arahan diisi', 'Lengkapkan kata kunci anda dan tekan Enter.', 'info');
    } else {
      shDispatchPrompt(item.prompt, false);
      arkibShadcnToast('Arahan dihantar', item.label, 'success');
    }
  }

  function renderCommandList() {
    var container = document.getElementById('sh-cmd-list');
    if (!container) return;
    var items = getFilteredCommands();
    if (!items.length) {
      container.innerHTML = '<div style="padding:18px;text-align:center;font-size:12.5px;color:var(--sh-muted-fg)">Tiada arahan sepadan ditemui.</div>';
      return;
    }
    var lastGroup = '';
    var html = '';
    items.forEach(function (it, idx) {
      if (it.group !== lastGroup) {
        lastGroup = it.group;
        html += '<div class="sh-cmd-group">' + it.group + '</div>';
      }
      html += '<button type="button" class="sh-cmd-item' + (idx === cmdState.selectedIdx ? ' is-selected' : '') + '" data-cmd-idx="' + idx + '">' +
        '<span>' + it.label + '</span>' +
        '<span class="sh-cmd-item-sub">' + it.sub + '</span>' +
        '</button>';
    });
    container.innerHTML = html;
    container.querySelectorAll('[data-cmd-idx]').forEach(function (btn) {
      btn.onclick = function () {
        var i = parseInt(btn.getAttribute('data-cmd-idx'), 10);
        if (items[i]) runCommandItem(items[i]);
      };
    });
  }

  function openCommandMenu() {
    var bd = ensureCommandDialog();
    cmdState.open = true;
    cmdState.query = '';
    cmdState.selectedIdx = 0;
    bd.classList.add('is-open');
    var inp = bd.querySelector('#sh-cmd-input');
    if (inp) { inp.value = ''; setTimeout(function () { inp.focus(); }, 20); }
    renderCommandList();
  }

  function closeCommandMenu() {
    var bd = document.getElementById('sh-cmd-backdrop');
    if (bd) bd.classList.remove('is-open');
    cmdState.open = false;
  }
  window.ArkibOpenCommandMenu = openCommandMenu;

  document.addEventListener('keydown', function (e) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      if (cmdState.open) closeCommandMenu();
      else openCommandMenu();
    }
  });

  /* --- shadcn AI Elements: Actions Toolbar + Sources/Citations Strip on Reply Boxes --- */
  function detectArchivalSources(text) {
    var sources = [];
    if (!text) return sources;
    if (/DBP|Bahasa Melayu|Transkripsi Rumi|Teks Jawi|ms-MY/i.test(text)) {
      sources.push({ label: 'DBP Lexicon (ms-MY)', badge: 'is-success' });
    }
    if (/Hijri|Masihi|Muharam|Safar|Rabiul|Syaaban|Ramadan|Syawal|Zulkaedah|Zulhijah/i.test(text)) {
      sources.push({ label: 'Hijri → Masihi Colophon', badge: 'is-outline' });
    }
    if (/C2PA|EXIF|ELA|Copy-Move|Ketulenan|Authenticity|HIGH|MEDIUM|LOW/i.test(text)) {
      sources.push({ label: '4-Layer Forensics Engine', badge: 'is-warning' });
    }
    if (/SHA-256|checksum_manifest|Integriti/i.test(text)) {
      sources.push({ label: 'SHA-256 Integrity Manifest', badge: 'is-success' });
    }
    if (/CodeFormer|Real-ESRGAN|Visual Copy Only|Sauvola|Signboard ROI/i.test(text)) {
      sources.push({ label: 'Visual Archival Pipeline', badge: 'is-outline' });
    }
    if (/YuNet|MobileFaceNet|Profil|Identiti/i.test(text)) {
      sources.push({ label: 'Archival Biometrics Store', badge: 'is-outline' });
    }
    return sources;
  }

  function stripArabicHarakatInElement(el) {
    if (!el) return;
    var walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT, null);
    var node;
    while ((node = walker.nextNode())) {
      var v = node.nodeValue;
      if (v && /[\u064B-\u065F\u0670\u06D6-\u06ED\u06A8\u06A6\u06CC]/.test(v)) {
        node.nodeValue = v
          .replace(/[\u064B-\u065F\u0670\u06D6-\u06ED]/g, '')
          .replace(/[\u06A8\u06A6]/g, 'ڤ')
          .replace(/\u06CC/g, 'ي');
      }
    }
  }

  var COT_ICON_BRAIN = '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5a3 3 0 1 0-5.997.125 4 4 0 0 0-2.526 5.77 4 4 0 0 0 .556 6.588A4 4 0 1 0 12 18Z"/><path d="M12 5a3 3 0 1 1 5.997.125 4 4 0 0 1 2.526 5.77 4 4 0 0 1-.556 6.588A4 4 0 1 1 12 18Z"/><path d="M15 13a4.5 4.5 0 0 1-3-4 4.5 4.5 0 0 1-3 4"/></svg>';
  var COT_ICON_IMG = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>';
  var COT_ICON_SCAN = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7V5a2 2 0 0 1 2-2h2"/><path d="M17 3h2a2 2 0 0 1 2 2v2"/><path d="M21 17v2a2 2 0 0 1-2 2h-2"/><path d="M7 21H5a2 2 0 0 1-2-2v-2"/><line x1="7" x2="17" y1="12" y2="12"/></svg>';
  var COT_ICON_CHECK = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="20 6 9 17 4 12"/></svg>';
  var COT_ICON_SPARK = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m12 3-1.9 5.8a2 2 0 0 1-1.3 1.3L3 12l5.8 1.9a2 2 0 0 1 1.3 1.3L12 21l1.9-5.8a2 2 0 0 1 1.3-1.3L21 12l-5.8-1.9a2 2 0 0 1-1.3-1.3Z"/></svg>';

  var cotStateMap = new WeakMap();
  var affectThinkTimer = null;

  function getConvoThinkKey() {
    return 'arkib_think_start_' + (window.location.pathname || '/');
  }
  function getOrSetConvoThinkStart() {
    var key = getConvoThinkKey();
    try {
      var raw = parseInt(sessionStorage.getItem(key) || '0', 10);
      if (raw > 0 && (Date.now() - raw) < 15 * 60 * 1000) return raw;
      var now = Date.now();
      sessionStorage.setItem(key, String(now));
      return now;
    } catch (_) {
      return Date.now();
    }
  }
  function clearConvoThinkStart() {
    try { sessionStorage.removeItem(getConvoThinkKey()); } catch (_) {}
  }

  var LIVE_TRACE_URL = 'http://' + (window.location.hostname || 'localhost') + ':8005/v1/live-trace';
  var latestBackendTrace = null;
  var liveTraceInFlight = false;

  function cotEsc(s) {
    return String(s || '')
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;');
  }

  function iconForTraceKind(kind, isDone) {
    if (kind === 'done') return COT_ICON_CHECK;
    if (kind === 'adapt' || kind === 'tool') return COT_ICON_SPARK;
    if (kind === 'memory') return COT_ICON_BRAIN;
    return isDone ? COT_ICON_SCAN : COT_ICON_SCAN;
  }

  function mapBackendTraceSteps(trace, isDoneAll) {
    if (!trace || !Array.isArray(trace.steps) || !trace.steps.length) return null;
    return trace.steps.map(function (st) {
      var done = isDoneAll || st.status === 'done' || !trace.active;
      return {
        icon: iconForTraceKind(st.kind, done),
        title: cotEsc(st.title || 'Processing'),
        desc: cotEsc(st.desc || ''),
        done: done
      };
    });
  }

  function pollBackendLiveTrace(onDone) {
    if (liveTraceInFlight) {
      if (typeof onDone === 'function') onDone(latestBackendTrace);
      return;
    }
    liveTraceInFlight = true;
    fetch(LIVE_TRACE_URL, { cache: 'no-store', headers: arkibAuthHeaders() })
      .then(function (r) { return r.ok ? r.json() : null; })
      .then(function (data) {
        if (data && Array.isArray(data.steps) && data.steps.length) {
          latestBackendTrace = data;
        }
        liveTraceInFlight = false;
        if (typeof onDone === 'function') onDone(latestBackendTrace);
      })
      .catch(function () {
        liveTraceInFlight = false;
        if (typeof onDone === 'function') onDone(latestBackendTrace);
      });
  }

  var COT_HISTORY_KEY = 'arkib_cot_history_v1';

  function cotTurnFingerprint(turnEl) {
    if (!turnEl) return '';
    var md = turnEl.querySelector('.markdown.prose.message-content');
    if (!md) return '';
    var txt = (md.innerText || '').replace(/\s+/g, ' ').trim();
    if (txt.length < 12) return '';
    return txt.slice(0, 100);
  }

  function savePersistedCot(turnEl, entry) {
    try {
      var fp = cotTurnFingerprint(turnEl);
      if (!fp || !entry || !entry.durTxt) return;
      var raw = localStorage.getItem(COT_HISTORY_KEY);
      var map = raw ? JSON.parse(raw) : {};
      if (!map || typeof map !== 'object') map = {};
      map[fp] = {
        durTxt: entry.durTxt,
        isImg: !!entry.isImg,
        steps: Array.isArray(entry.steps) ? entry.steps : [],
        savedAt: Date.now()
      };
      // Keep most recent 50 entries
      var keys = Object.keys(map);
      if (keys.length > 50) {
        keys.sort(function (a, b) { return (map[a].savedAt || 0) - (map[b].savedAt || 0); });
        for (var i = 0; i < keys.length - 50; i++) delete map[keys[i]];
      }
      localStorage.setItem(COT_HISTORY_KEY, JSON.stringify(map));
    } catch (_) {}
  }

  function loadPersistedCot(turnEl) {
    try {
      var fp = cotTurnFingerprint(turnEl);
      if (!fp) return null;
      var raw = localStorage.getItem(COT_HISTORY_KEY);
      if (!raw) return null;
      var map = JSON.parse(raw);
      if (!map || !map[fp]) return null;
      return {
        done: true,
        durTxt: map[fp].durTxt,
        isImg: !!map[fp].isImg,
        steps: Array.isArray(map[fp].steps) ? map[fp].steps : null
      };
    } catch (_) {
      return null;
    }
  }

  function detectRealTurnSteps(turnEl, isImg, isDoneAll, startedAt) {
    var refStart = startedAt || 0;
    if (
      latestBackendTrace &&
      Array.isArray(latestBackendTrace.steps) &&
      latestBackendTrace.steps.length &&
      (latestBackendTrace.active || (refStart > 0 && (latestBackendTrace.started_at_ms || 0) >= (refStart - 2000)))
    ) {
      var mapped = mapBackendTraceSteps(latestBackendTrace, isDoneAll);
      // Never show premature "Generated response" / "Jawapan sedia" / "Response ready" while still thinking
      if (!isDoneAll && mapped && mapped.length) {
        mapped = mapped.filter(function (st) {
          var t = String(st.title || '').toLowerCase();
          return t !== 'generated response' && t !== 'menjana jawapan' && t !== 'generating response';
        });
      }
      if (mapped && mapped.length) return mapped;
    }

    var steps = [];
    var flowCard = turnEl ? turnEl.querySelector('[data-arkib-flow-card]') : null;
    var mdEl = turnEl ? turnEl.querySelector('.markdown.prose.message-content') : null;
    var hasText = !!(mdEl && (mdEl.innerText || '').trim().length > 0);
    var toolLabel = '';
    var toolRunning = false;
    if (flowCard) {
      toolRunning = flowCard.classList.contains('is-running');
      var crumbs = flowCard.querySelector('.arkib-flow-crumbs');
      if (crumbs) {
        var parts = (crumbs.textContent || '').split(/[>›]/).map(function (s) { return s.trim(); }).filter(Boolean);
        if (parts.length) toolLabel = parts[parts.length - 1];
      }
      if (!toolLabel) toolLabel = 'Archival pipeline';
    }

    // Step 1: Clean single-step analysis indicator
    var step1Done = isDoneAll || !!flowCard || hasText;
    steps.push({
      icon: isImg ? COT_ICON_IMG : COT_ICON_SCAN,
      title: isImg ? 'Menganalisis imej...' : 'Menyemak permintaan...',
      desc: isImg ? (step1Done ? 'Analisis imej selesai' : 'Membaca teks dan elemen visual dalam imej') : (step1Done ? 'Selesai' : 'Memahami soalan dan konteks'),
      done: step1Done
    });

    // Step 2: ONLY shown when text actually finishes streaming
    if (isDoneAll) {
      steps.push({
        icon: COT_ICON_CHECK,
        title: 'Menjana jawapan',
        desc: 'Jawapan sedia',
        done: true
      });
    }
    return steps;
  }

  function formatMinSec(totalSec) {
    var s = Math.max(0, Math.floor(totalSec || 0));
    if (s < 60) return s + 's';
    var m = Math.floor(s / 60);
    var rem = s % 60;
    return m + 'm ' + (rem < 10 ? '0' + rem : String(rem)) + 's';
  }

  function turnHasImageContext() {
    var imgs = document.querySelectorAll('main img[src], [data-testid*="message"] img[src]');
    for (var i = 0; i < imgs.length; i++) {
      var s = imgs[i].getAttribute('src') || '';
      if (s && !/favicon|avatar|icon|logo/i.test(s)) return true;
    }
    return false;
  }

  function renderRealCotStepsHtml(steps) {
    var html = '';
    for (var i = 0; i < steps.length; i++) {
      var st = steps[i];
      var cls = 'ai-cot-step ' + (st.done ? 'is-complete' : 'is-active');
      var ico = st.done ? st.icon : '<span class="affect-ts-pulse"></span>';
      html +=
        '<div class="' + cls + '">' +
          '<div class="ai-cot-rail">' +
            '<span class="ai-cot-icon" aria-hidden="true">' + ico + '</span>' +
            (i < steps.length - 1 ? '<span class="ai-cot-line" aria-hidden="true"></span>' : '') +
          '</div>' +
          '<div class="ai-cot-text">' +
            '<div class="ai-cot-title">' + st.title + '</div>' +
            '<div class="ai-cot-desc">' + st.desc + '</div>' +
          '</div>' +
        '</div>';
    }
    return html;
  }

  function finalizeAffectThinking(el, turnEl) {
    if (!el || el.getAttribute('data-cot-done') === '1') return;
    el.setAttribute('data-cot-done', '1');
    el.classList.remove('affect-thinking-live');
    el.classList.add('is-done', 'is-collapsed');
    clearConvoThinkStart();
    var started = parseInt(el.getAttribute('data-started-at') || String(Date.now()), 10);
    var sec = Math.max(1, Math.floor((Date.now() - started) / 1000));
    var durTxt = formatMinSec(sec);
    var isImg = el.getAttribute('data-cot-kind') === 'image';
    var steps = detectRealTurnSteps(turnEl, isImg, true, started);
    if (turnEl) {
      var doneObj = { done: true, durTxt: durTxt, isImg: isImg, steps: steps };
      cotStateMap.set(turnEl, doneObj);
      savePersistedCot(turnEl, doneObj);
    }

    var icoSlot = el.querySelector('.ai-cot-head-icon');
    if (icoSlot) icoSlot.innerHTML = COT_ICON_BRAIN;
    var lbl = el.querySelector('.affect-thinking-text');
    if (lbl) lbl.textContent = 'Thought for ' + durTxt;
    var elSpan = el.querySelector('.affect-thinking-elapsed');
    if (elSpan) elSpan.textContent = '';
    var skel = el.querySelector('.affect-skeleton-block');
    if (skel) skel.remove();
    if (turnEl) {
      turnEl.querySelectorAll('.affect-skeleton-standalone').forEach(function (s) { s.remove(); });
    }
    var stepsEl = el.querySelector('.ai-cot-steps');
    if (stepsEl) stepsEl.innerHTML = renderRealCotStepsHtml(steps);
    var toggle = el.querySelector('.affect-cot-toggle');
    if (toggle) toggle.setAttribute('aria-expanded', 'false');
    var body = el.querySelector('.affect-cot-body');
    if (body) body.style.display = 'none';

    // One final fetch to ensure fast/completed backend steps are captured after finish
    pollBackendLiveTrace(function (tr) {
      if (!tr || !Array.isArray(tr.steps) || !tr.steps.length) return;
      if ((tr.started_at_ms || 0) < (started - 10000)) return;
      var finalSteps = mapBackendTraceSteps(tr, true);
      if (!finalSteps || !finalSteps.length) return;
      if (turnEl) {
        var finalObj = { done: true, durTxt: durTxt, isImg: isImg, steps: finalSteps };
        cotStateMap.set(turnEl, finalObj);
        savePersistedCot(turnEl, finalObj);
      }
      var box = el.querySelector('.ai-cot-steps');
      if (box) box.innerHTML = renderRealCotStepsHtml(finalSteps);
    });
  }

  function buildCotElement(isImg, startedAt, doneDurTxt, turnEl, savedSteps) {
    var isDone = !!doneDurTxt;
    var steps = savedSteps || detectRealTurnSteps(turnEl, isImg, isDone, startedAt);
    var elapsed0 = Math.max(0, Math.floor((Date.now() - (startedAt || Date.now())) / 1000));
    var wrap = document.createElement('div');
    wrap.className = 'affect-thinking-state ai-cot-root' + (isDone ? ' is-done is-collapsed' : ' affect-thinking-live');
    wrap.setAttribute('data-ai-cot', '1');
    wrap.setAttribute('data-cot-kind', isImg ? 'image' : 'text');
    wrap.setAttribute('data-started-at', String(startedAt || Date.now()));
    if (isDone) wrap.setAttribute('data-cot-done', '1');
    wrap.innerHTML =
      '<button type="button" class="affect-ts-header affect-cot-toggle" aria-expanded="' + (isDone ? 'false' : 'true') + '">' +
        '<span class="affect-ts-left">' +
          '<span class="ai-cot-head-icon">' +
            (isDone ? COT_ICON_BRAIN : '<span class="affect-thinking-dots"><span class="affect-thinking-dot"></span><span class="affect-thinking-dot"></span><span class="affect-thinking-dot"></span></span>') +
          '</span>' +
          '<span class="affect-thinking-text">' + (isDone ? ('Thought for ' + doneDurTxt) : 'Thinking...') + '</span>' +
          '<svg class="affect-cot-chev" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="6 9 12 15 18 9"></polyline></svg>' +
        '</span>' +
        '<span class="affect-thinking-elapsed">' + (isDone ? '' : formatMinSec(elapsed0)) + '</span>' +
      '</button>' +
      '<div class="affect-cot-body"' + (isDone ? ' style="display:none"' : '') + '>' +
        '<div class="ai-cot-steps">' + renderRealCotStepsHtml(steps) + '</div>' +
      '</div>';
    return wrap;
  }

  if (!window.__arkibCotClickBound) {
    window.__arkibCotClickBound = true;
    document.addEventListener('pointerdown', function (e) {
      var target = e.target && e.target.nodeType === 3 ? e.target.parentElement : e.target;
      if (!target || !target.closest) return;

      // 1. Toggle Thinking / Chain of Thought
      var cotBtn = target.closest('.affect-cot-toggle');
      if (cotBtn) {
        var wrap = cotBtn.closest('.affect-thinking-state');
        if (wrap) {
          e.preventDefault();
          e.stopPropagation();
          var collapsed = wrap.classList.toggle('is-collapsed');
          wrap.setAttribute('data-user-collapsed', collapsed ? '1' : '0');
          cotBtn.setAttribute('aria-expanded', collapsed ? 'false' : 'true');
          var body = wrap.querySelector('.affect-cot-body');
          if (body) body.style.display = collapsed ? 'none' : '';
        }
        return;
      }

      // 2. Toggle Trace
      var traceBtn = target.closest('.sh-trace-head');
      if (traceBtn) {
        var card = traceBtn.closest('.sh-trace-card');
        if (card) {
          e.preventDefault();
          e.stopPropagation();
          var tCollapsed = card.classList.toggle('is-collapsed');
          card.setAttribute('data-user-collapsed', tCollapsed ? '1' : '0');
          traceBtn.setAttribute('aria-expanded', tCollapsed ? 'false' : 'true');
          var spans = card.querySelector('.sh-trace-spans');
          if (spans) spans.style.display = tCollapsed ? 'none' : '';
        }
      }
    }, true);
  }

  var AFFECT_SKELETON_HTML =
    '<div class="affect-skeleton-block" aria-hidden="true">' +
      '<div class="affect-skeleton-line" style="width:92%"></div>' +
      '<div class="affect-skeleton-line" style="width:76%"></div>' +
      '<div class="affect-skeleton-line" style="width:54%"></div>' +
    '</div>';

  function hideRedundantAgentChrome(turnEl, isThinking) {
    if (!turnEl) return;
    // 1. Always hide "Enterprise Vision & Identity" sender header and raw "Ran/Running arkib-tools" pills on assistant turns
    var candidates = turnEl.querySelectorAll('h2, header, div, span, button');
    for (var i = 0; i < candidates.length; i++) {
      var el = candidates[i];
      if (el.closest('.affect-thinking-live') || el.closest('.affect-thinking-state') || el.closest('.markdown') || el.closest('[data-arkib-flow-card]')) continue;
      var txt = (el.textContent || '').trim();
      if (
        /^(Enterprise Vision & Identity|ArkibVision Assistant \(Recommended\)|Read Jawi Script|Read Printed Documents & PDFs|Malay ↔ English Translator \(DBP\)|Enhance & Restore Photos|Identify People in Photos|Check Photo & File Authenticity|Describe Photos & Landmarks|Describe Photos & Search Archive|Search Archive Records|ArkibVision Orchestrator|Jawi HTR \(Kraken 7\.3\)|Document OCR \(Printed\)|DBP Malay Translator|Image Restoration & Upscale|Face Biometrics & ID|Media Forensics & Authenticity|Scene & Object Vision|Archive Search & Catalog|All-in-One \(Full ArkibVision\))$/.test(txt) ||
        /^(Ran|Running)\s+arkib-[a-z0-9-]+\b/i.test(txt)
      ) {
        var row = el.closest('h2') || (el.tagName === 'BUTTON' ? el : el.parentElement);
        if (row && turnEl.contains(row) && !row.querySelector('.markdown') && !row.querySelector('.affect-thinking-state') && !row.querySelector('[data-arkib-flow-card]')) {
          row.setAttribute('data-arkib-hide-sender', '1');
        } else {
          el.setAttribute('data-arkib-hide-sender', '1');
        }
      } else if (/^\d+\s*\/\s*\d+$/.test(txt) && el.children.length === 0) {
        // Hide LibreChat "< 2 / 2 >" regenerated-response sibling pagination switcher
        var pRow = el.parentElement;
        if (pRow && turnEl.contains(pRow) && pRow.querySelectorAll('button').length >= 2 && !pRow.querySelector('.markdown')) {
          pRow.setAttribute('data-arkib-hide-branch', '1');
        }
      }
    }

    // 2. While thinking, hide LibreChat's raw white pulsing dot & standalone elapsed timer (e.g. "5s" / "1m 15s")
    if (!isThinking) {
      turnEl.querySelectorAll('[data-arkib-hide-raw-think="1"]').forEach(function (n) {
        n.removeAttribute('data-arkib-hide-raw-think');
      });
      return;
    }

    var els = turnEl.querySelectorAll('div, span, p, time, small');
    for (var j = 0; j < els.length; j++) {
      var node = els[j];
      if (node.closest('.affect-thinking-live') || node.closest('[data-arkib-flow-card]') || node.closest('.markdown')) continue;
      var t = (node.textContent || '').trim();
      // Hide standalone LibreChat elapsed time under the white dot (e.g. "5s", "9s", "1m 15s")
      if (/^\d+\s*s$|^\d+\s*m\s*\d+\s*s$/i.test(t) && node.children.length <= 1) {
        node.setAttribute('data-arkib-hide-raw-think', '1');
        continue;
      }
      // Hide LibreChat's raw white pulsing circle dot (rounded-full / small empty circle before text streams)
      if (!t && !node.querySelector('img, svg, table, button, input')) {
        var cls = String(node.className || '');
        if (/rounded-full|animate-pulse|result-streaming|streaming|dot/i.test(cls)) {
          node.setAttribute('data-arkib-hide-raw-think', '1');
        } else {
          var rect = node.getBoundingClientRect ? node.getBoundingClientRect() : null;
          if (rect && rect.width >= 6 && rect.width <= 20 && rect.height >= 6 && rect.height <= 20 && Math.abs(rect.width - rect.height) <= 2) {
            node.setAttribute('data-arkib-hide-raw-think', '1');
          }
        }
      }
    }
  }

  function syncAffectThinkingState() {
    var stopBtn = document.querySelector('button[data-testid="composer-stop-button"], button[aria-label*="Stop"], button[aria-label*="Henti"], button[data-testid*="stop"]');
    var streamingMds = document.querySelectorAll('.agent-turn .markdown.prose.message-content.result-streaming, .agent-turn .markdown.prose.message-content.submitting');
    var turns = document.querySelectorAll('.agent-turn');
    var lastTurn = turns.length ? turns[turns.length - 1] : null;
    var activeTurn = streamingMds.length
      ? (streamingMds[streamingMds.length - 1].closest('.agent-turn') || lastTurn)
      : (stopBtn ? lastTurn : null);

    // Hide "Enterprise Vision & Identity" header & re-attach completed Chain of Thought if React re-rendered the turn
    turns.forEach(function (t) {
      if (t.closest('#rf-admin-stage') || t.closest('#ac-drawer')) return;
      hideRedundantAgentChrome(t, t === activeTurn);
      if (t !== activeTurn) {
        var saved = cotStateMap.get(t) || loadPersistedCot(t);
        if (saved && saved.done && !t.querySelector('[data-ai-cot="1"]')) {
          cotStateMap.set(t, saved);
          var tMd = t.querySelector('.markdown.prose.message-content');
          var restored = buildCotElement(saved.isImg, Date.now(), saved.durTxt, t, saved.steps);
          if (tMd && tMd.parentNode) tMd.parentNode.insertBefore(restored, tMd);
        }
      }
    });

    // Finalize any previously active thinking blocks on non-active turns into a collapsed Chain of Thought
    document.querySelectorAll('.affect-thinking-live').forEach(function (el) {
      if (!activeTurn || !activeTurn.contains(el)) {
        var oldTurn = el.closest('.agent-turn');
        if (oldTurn) {
          oldTurn.classList.remove('affect-is-thinking');
          hideRedundantAgentChrome(oldTurn, false);
        }
        finalizeAffectThinking(el, oldTurn);
      }
    });

    if (!activeTurn || activeTurn.closest('#rf-admin-stage') || activeTurn.closest('#ac-drawer')) {
      if (affectThinkTimer) { clearInterval(affectThinkTimer); affectThinkTimer = null; }
      return;
    }

    // Once finished (substantial answer rendered and stopBtn gone), collapse into clickable Chain of Thought
    var mdEl = activeTurn.querySelector('.markdown.prose.message-content');
    var hasFullText = mdEl && (mdEl.innerText || '').trim().length > 40 && !stopBtn;
    if (hasFullText) {
      activeTurn.classList.remove('affect-is-thinking');
      hideRedundantAgentChrome(activeTurn, false);
      var ex = activeTurn.querySelector('.affect-thinking-live');
      if (ex) finalizeAffectThinking(ex, activeTurn);
      return;
    }

    activeTurn.classList.add('affect-is-thinking');
    hideRedundantAgentChrome(activeTurn, true);

    // Deduplicate: ensure strictly ONE thinking block per active turn (never render both live + done accordions)
    var allCots = activeTurn.querySelectorAll('[data-ai-cot="1"]');
    var wrap = activeTurn.querySelector('.affect-thinking-live') || (allCots.length ? allCots[0] : null);
    if (allCots.length > 1) {
      for (var d = 0; d < allCots.length; d++) {
        if (allCots[d] !== wrap) allCots[d].remove();
      }
    }
    if (wrap && !wrap.classList.contains('affect-thinking-live')) {
      wrap.removeAttribute('data-cot-done');
      wrap.classList.remove('is-done', 'is-collapsed');
      wrap.classList.add('affect-thinking-live');
      var lblEl = wrap.querySelector('.affect-thinking-text');
      if (lblEl) lblEl.textContent = 'Thinking...';
      var bEl = wrap.querySelector('.affect-cot-body');
      if (bEl) bEl.style.display = '';
    }
    var flowCard = activeTurn.querySelector('[data-arkib-flow-card]');
    var topAnchor = flowCard || mdEl;
    if (!wrap) {
      var isImg = turnHasImageContext();
      var persistedStart = getOrSetConvoThinkStart();
      if (latestBackendTrace && !latestBackendTrace.active && (latestBackendTrace.started_at_ms || 0) < (persistedStart - 2000)) {
        latestBackendTrace = null;
      }
      wrap = buildCotElement(isImg, persistedStart, '', activeTurn, null);
      if (topAnchor && topAnchor.parentNode) topAnchor.parentNode.insertBefore(wrap, topAnchor);
      else if (activeTurn.firstChild) activeTurn.insertBefore(wrap, activeTurn.firstChild);
      else activeTurn.appendChild(wrap);
    } else {
      // Keep Chain of Thought at the TOP (above Trace and above the streaming answer)
      if (topAnchor && topAnchor.parentNode) {
        if (wrap.parentNode !== topAnchor.parentNode || wrap.nextElementSibling !== topAnchor) {
          topAnchor.parentNode.insertBefore(wrap, topAnchor);
        }
      } else if (activeTurn.firstElementChild && activeTurn.firstElementChild !== wrap) {
        activeTurn.insertBefore(wrap, activeTurn.firstElementChild);
      }
      // Refresh real event-driven steps whenever tool/streaming state changes
      var liveIsImg = wrap.getAttribute('data-cot-kind') === 'image';
      var liveStarted = parseInt(wrap.getAttribute('data-started-at') || '0', 10);
      var liveSteps = detectRealTurnSteps(activeTurn, liveIsImg, false, liveStarted);
      var liveSig = liveSteps.map(function (s) { return s.title + ':' + s.desc + ':' + (s.done ? 1 : 0); }).join('|');
      if (wrap.getAttribute('data-real-sig') !== liveSig) {
        wrap.setAttribute('data-real-sig', liveSig);
        var stBox = wrap.querySelector('.ai-cot-steps');
        if (stBox) stBox.innerHTML = renderRealCotStepsHtml(liveSteps);
      }
    }

    // Place Skeleton BELOW both Thinking and Trace (right where the answer will stream), and hide once text streams
    var hasStreamingText = !!(mdEl && (mdEl.innerText || '').trim().length > 0);
    var skel = activeTurn.querySelector('.affect-skeleton-standalone');
    if (hasStreamingText) {
      if (skel) skel.remove();
    } else {
      if (!skel) {
        var tmp = document.createElement('div');
        tmp.innerHTML = AFFECT_SKELETON_HTML;
        skel = tmp.firstElementChild;
        if (skel) skel.classList.add('affect-skeleton-standalone');
      }
      if (skel) {
        if (flowCard && flowCard.parentNode) {
          // Always place Skeleton strictly AFTER Trace so order is: Thinking -> Trace -> Skeleton
          if (skel.parentNode !== flowCard.parentNode || flowCard.nextElementSibling !== skel) {
            flowCard.parentNode.insertBefore(skel, flowCard.nextSibling);
          }
        } else if (mdEl && mdEl.parentNode) {
          if (skel.parentNode !== mdEl.parentNode || skel.nextElementSibling !== mdEl) {
            mdEl.parentNode.insertBefore(skel, mdEl);
          }
        } else if (activeTurn.lastElementChild !== skel) {
          activeTurn.appendChild(skel);
        }
      }
    }

    if (!affectThinkTimer) {
      affectThinkTimer = setInterval(function () {
        var live = document.querySelector('.affect-thinking-live');
        if (!live) {
          clearInterval(affectThinkTimer);
          affectThinkTimer = null;
          return;
        }
        var turn = live.closest('.agent-turn');
        if (turn) hideRedundantAgentChrome(turn, true);
        var started = parseInt(live.getAttribute('data-started-at') || String(Date.now()), 10);
        var sec = Math.max(0, Math.floor((Date.now() - started) / 1000));
        var elSpan = live.querySelector('.affect-thinking-elapsed');
        if (elSpan) elSpan.textContent = formatMinSec(sec);
        if (turn) {
          var isImg = live.getAttribute('data-cot-kind') === 'image';
          pollBackendLiveTrace(function () {
            var steps = detectRealTurnSteps(turn, isImg, false, started);
            var sig = steps.map(function (s) { return s.title + ':' + s.desc + ':' + (s.done ? 1 : 0); }).join('|');
            if (live.getAttribute('data-real-sig') !== sig) {
              live.setAttribute('data-real-sig', sig);
              var stepsEl = live.querySelector('.ai-cot-steps');
              if (stepsEl) stepsEl.innerHTML = renderRealCotStepsHtml(steps);
            }
          });
        }
      }, 700);
    }
  }

  function hideDecorativeModelLogos() {
    var modelNameRe = /^(ArkibVision Assistant \(Recommended\)|Read Jawi Script|Read Printed Documents & PDFs|Malay ↔ English Translator \(DBP\)|Enhance & Restore Photos|Identify People in Photos|Check Photo & File Authenticity|Describe Photos & Landmarks|Describe Photos & Search Archive|Search Archive Records|ArkibVision Orchestrator|Jawi HTR \(Kraken 7\.3\)|Document OCR \(Printed\)|DBP Malay Translator|Image Restoration & Upscale|Face Biometrics & ID|Media Forensics & Authenticity|Scene & Object Vision|Archive Search & Catalog|All-in-One \(Full ArkibVision\)|Enterprise Vision & Identity|Scene & Archive Assistant)$/;
    // 1. Hide leading robot/Qwen icons inside Model Picker button, Model Picker dropdown, and Agent dropdown
    document.querySelectorAll('button, [role="option"], [role="menuitem"], [role="menuitemradio"], [data-radix-collection-item]').forEach(function (item) {
      if (item.closest('#rf-admin-stage') || item.closest('#ac-drawer') || item.closest('nav')) return;
      var txt = (item.textContent || '').trim();
      var hasModelText = false;
      item.querySelectorAll('span, div, p').forEach(function (n) {
        if (n.children.length === 0 && modelNameRe.test((n.textContent || '').trim())) hasModelText = true;
      });
      if (!hasModelText && !modelNameRe.test(txt)) return;
      // Hide leading icon (img or first svg/icon-wrapper before text, never the chevron/pin/check on the right)
      var firstIcon = item.querySelector('img, svg.icon-md, svg.icon-sm, svg.h-5.w-5, svg.h-4.w-4, .icon-md, .icon-sm');
      if (firstIcon && !firstIcon.closest('button[aria-label*="Pin"]')) {
        var box = firstIcon.parentElement;
        if (box && box !== item && box.children.length === 1 && (box.textContent || '').trim() === '') {
          box.style.display = 'none';
        } else {
          firstIcon.style.display = 'none';
        }
      }
      // Also hide any leading direct-child icon div/span containing only an svg or img
      for (var i = 0; i < Math.min(2, item.children.length); i++) {
        var ch = item.children[i];
        if ((ch.textContent || '').trim() === '' && ch.querySelector('svg, img')) {
          ch.style.display = 'none';
          break;
        }
      }
    });

    // 2. Hide center landing/welcome feather or robot circle icon (and its outer empty circle) next to the greeting
    var mainEl = document.querySelector('main');
    if (mainEl) {
      mainEl.querySelectorAll('.avatar-stroke').forEach(function (strokeEl) {
        if (strokeEl.closest('form') || strokeEl.closest('.agent-turn') || strokeEl.closest('button') || strokeEl.closest('#rf-admin-stage') || strokeEl.closest('#ac-drawer')) return;
        var outer = strokeEl.parentElement;
        if (outer && outer !== mainEl && /\bsize-10\b/.test(outer.className || '')) {
          outer.style.display = 'none';
        }
      });
      mainEl.querySelectorAll('img[src*="logo"], img[src*="feather"], svg').forEach(function (el) {
        if (el.closest('form') || el.closest('.agent-turn') || el.closest('button') || el.closest('#rf-admin-stage') || el.closest('#ac-drawer')) return;
        var r = el.getBoundingClientRect ? el.getBoundingClientRect() : null;
        if (r && r.width >= 24 && r.height >= 24) {
          var wrap = el.parentElement;
          if (wrap && wrap !== mainEl && (wrap.textContent || '').trim() === '' && wrap.children.length === 1) {
            wrap.style.display = 'none';
          } else {
            el.style.display = 'none';
          }
        }
      });
    }
  }

  function enhanceReplyBoxesWithShadcn() {
    hideDecorativeModelLogos();
    syncAffectThinkingState();

    // Hide internal translation debug notes ("Glossary Locks & Filters", "No Indonesian leakage detected")
    document.querySelectorAll('.agent-turn .markdown.prose.message-content p, .agent-turn .markdown.prose.message-content li').forEach(function (el) {
      if (el.closest('#rf-admin-stage') || el.closest('#ac-drawer')) return;
      var t = (el.textContent || '').trim();
      if (/^Glossary Locks\s*(&|and)?\s*Filters:?$/i.test(t)) {
        el.style.display = 'none';
        if (el.nextElementSibling && (el.nextElementSibling.tagName === 'UL' || el.nextElementSibling.tagName === 'OL')) {
          el.nextElementSibling.style.display = 'none';
        }
      } else if (/^No Indonesian leakage detected\.?$/i.test(t)) {
        el.style.display = 'none';
      }
    });

    // Continuously strip Arabic harakat/baris marks even as tokens stream in live chat & Canvas drawer
    document.querySelectorAll('main p, main li, main td, main th, main blockquote, .arkib-reply-box, .markdown, [data-testid*="message"], #ac-drawer [dir="rtl"], #ac-drawer .ac-diff-box').forEach(function (el) {
      if (el.closest('#rf-admin-stage')) return;
      stripArabicHarakatInElement(el);
    });
    var boxes = document.querySelectorAll('.arkib-reply-box:not([data-sh-enhanced])');
    boxes.forEach(function (box) {
      if (box.closest('#rf-admin-stage') || box.closest('#ac-drawer')) return;
      var txt = (box.innerText || '').trim();
      if (txt.length < 18) return;
      box.setAttribute('data-sh-enhanced', '1');

      var footer = document.createElement('div');
      footer.className = 'sh-ai-footer';

      var sources = detectArchivalSources(txt);
      if (sources.length) {
        var srcWrap = document.createElement('div');
        srcWrap.className = 'sh-sources-wrap';
        srcWrap.innerHTML =
          '<button type="button" class="sh-sources-trigger">' +
          '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H20v20H6.5a2.5 2.5 0 0 1 0-5H20"/></svg>' +
          '<span>Sumber &amp; Pengesahan (' + sources.length + ')</span>' +
          '</button>' +
          '<div class="sh-sources-list">' +
          sources.map(function (s) {
            return '<span class="sh-badge ' + s.badge + '">' + s.label + '</span>';
          }).join('') +
          '</div>';
        var trig = srcWrap.querySelector('.sh-sources-trigger');
        var list = srcWrap.querySelector('.sh-sources-list');
        trig.onclick = function () { list.classList.toggle('is-open'); };
        footer.appendChild(srcWrap);
      }

      var actions = document.createElement('div');
      actions.className = 'sh-ai-actions';
      actions.innerHTML =
        '<button type="button" class="sh-action-btn" data-sh-act="copy" title="Salin jawapan">' +
        '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect width="14" height="14" x="8" y="8" rx="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>' +
        '<span>Salin</span></button>' +
        '<button type="button" class="sh-action-btn" data-sh-act="cmd" title="Menu Arahan (Ctrl+K)">' +
        '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M18 3a3 3 0 0 0-3 3v12a3 3 0 0 0 3 3 3 3 0 0 0 3-3 3 3 0 0 0-3-3H6a3 3 0 0 0-3 3 3 3 0 0 0 3 3 3 3 0 0 0 3-3V6a3 3 0 0 0-3-3 3 3 0 0 0-3 3 3 3 0 0 0 3 3h12a3 3 0 0 0 3-3 3 3 0 0 0-3-3z"/></svg>' +
        '<span>Arahan</span></button>' +
        '<button type="button" class="sh-action-btn" data-sh-act="like" title="Jawapan tepat">' +
        '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M7 10v12"/><path d="M15 5.88 14 10h5.83a2 2 0 0 1 1.92 2.56l-2.33 8A2 2 0 0 1 17.5 22H4a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2h2.76a2 2 0 0 0 1.79-1.11L12 2a3.13 3.13 0 0 1 3 3.88Z"/></svg>' +
        '</button>';

      actions.querySelector('[data-sh-act="copy"]').onclick = function () {
        var clean = (box.cloneNode(true));
        var f = clean.querySelector('.sh-ai-footer');
        if (f) f.remove();
        var textToCopy = (clean.innerText || '').trim();
        if (navigator.clipboard && navigator.clipboard.writeText) {
          navigator.clipboard.writeText(textToCopy).then(function () {
            arkibShadcnToast('Disalin ke papan keratan', 'Teks jawapan arkib sedia ditampal.', 'success');
          }).catch(function () {});
        }
      };
      actions.querySelector('[data-sh-act="cmd"]').onclick = function () {
        openCommandMenu();
      };
      var likeBtn = actions.querySelector('[data-sh-act="like"]');
      likeBtn.onclick = function () {
        likeBtn.classList.toggle('is-active');
        if (likeBtn.classList.contains('is-active')) {
          arkibShadcnToast('Terima kasih!', 'Maklum balas direkodkan.', 'success');
        }
      };

      footer.appendChild(actions);
      box.appendChild(footer);
    });

    // Clean up any legacy unscoped dismissal keys from sessionStorage once per page load
    if (!window.__arkibCleanedLegacyQKeys) {
      window.__arkibCleanedLegacyQKeys = true;
      try {
        for (var sk = sessionStorage.length - 1; sk >= 0; sk--) {
          var kName = sessionStorage.key(sk);
          if (kName && kName.indexOf('arkib_q_closed:') === 0) {
            sessionStorage.removeItem(kName);
          }
        }
      } catch (_) {}
    }
    if (!window.__arkibClosedQNodes) {
      window.__arkibClosedQNodes = new WeakSet();
    }

    // ─── SDUI Envelope & HMAC Consent Token Extraction Helpers ───
    function extractRawMarkdownFromFiber(startEl) {
      var collected = [];
      try {
        var el = startEl;
        for (var up = 0; el && up < 5; up++, el = el.parentElement) {
          var keys = Object.keys(el);
          var fKey = '';
          for (var ki = 0; ki < keys.length; ki++) {
            if (keys[ki].indexOf('__reactFiber$') === 0 || keys[ki].indexOf('__reactProps$') === 0) {
              fKey = keys[ki];
              break;
            }
          }
          if (!fKey) continue;
          var node = el[fKey];
          for (var hop = 0; node && hop < 14; hop++, node = node.return) {
            var props = node.memoizedProps || node.pendingProps || node;
            if (!props || typeof props !== 'object') continue;
            var cands = [props.content, props.text, props.markdown, typeof props.children === 'string' ? props.children : null];
            for (var ci = 0; ci < cands.length; ci++) {
              if (typeof cands[ci] === 'string' && (cands[ci].indexOf('ARKIB_UI:') !== -1 || cands[ci].indexOf('ARKIB_CONSENT:') !== -1)) {
                collected.push(cands[ci]);
              }
            }
          }
          if (collected.length) break;
        }
      } catch (_) {}
      return collected.join('\n');
    }

    function collectArkibCommentCandidates(box, msgWrap) {
      var sources = [];
      if (box) {
        try {
          var tw = document.createTreeWalker(box, NodeFilter.SHOW_COMMENT, null);
          var cm;
          while ((cm = tw.nextNode())) {
            if (cm.nodeValue) sources.push('<!--' + cm.nodeValue + '-->');
          }
        } catch (_) {}
        if (box.innerHTML) sources.push(box.innerHTML);
        if (box.textContent) sources.push(box.textContent);
      }
      if (msgWrap && msgWrap !== box) {
        try {
          var tw2 = document.createTreeWalker(msgWrap, NodeFilter.SHOW_COMMENT, null);
          var cm2;
          while ((cm2 = tw2.nextNode())) {
            if (cm2.nodeValue) sources.push('<!--' + cm2.nodeValue + '-->');
          }
        } catch (_) {}
      }
      var fiberRaw = extractRawMarkdownFromFiber(box || msgWrap);
      if (fiberRaw) sources.push(fiberRaw);
      return sources;
    }

    function stripArkibHiddenCommentsFromDom(box) {
      if (!box) return;
      var commentRe = /<!--\s*ARKIB_(?:UI|CONSENT):[\s\S]*?-->/gi;
      try {
        var tw = document.createTreeWalker(box, NodeFilter.SHOW_TEXT, null);
        var toClean = [];
        var tn;
        while ((tn = tw.nextNode())) {
          if (tn.nodeValue && /ARKIB_(?:UI|CONSENT):/i.test(tn.nodeValue)) {
            toClean.push(tn);
          }
        }
        toClean.forEach(function (node) {
          var nextVal = node.nodeValue.replace(commentRe, '').trim();
          node.nodeValue = nextVal;
          var p = node.parentElement;
          if (p && p.tagName === 'P' && !(p.textContent || '').trim() && !p.querySelector('img, button, svg')) {
            p.remove();
          }
        });
      } catch (_) {}
    }

    function extractArkibUiEnvelope(box, msgWrap) {
      if (box && box.__arkibUiEnvelope) return box.__arkibUiEnvelope;
      var sources = collectArkibCommentCandidates(box, msgWrap);
      var re = /<!--\s*ARKIB_UI:(\{[\s\S]*?\})\s*-->/i;
      for (var i = 0; i < sources.length; i++) {
        var m = String(sources[i] || '').match(re);
        if (m && m[1]) {
          try {
            var parsed = JSON.parse(m[1]);
            if (parsed && typeof parsed === 'object' && Array.isArray(parsed.actions)) {
              if (box) box.__arkibUiEnvelope = parsed;
              return parsed;
            }
          } catch (_) {}
        }
      }
      return null;
    }

    function extractArkibConsentToken(box, msgWrap) {
      var sources = collectArkibCommentCandidates(box, msgWrap);
      var re = /<!--\s*ARKIB_CONSENT:([A-Za-z0-9._-]+)\s*-->/i;
      for (var i = 0; i < sources.length; i++) {
        var m = String(sources[i] || '').match(re);
        if (m && m[1]) return m[1].trim();
      }
      return '';
    }

    function buildChoicesFromArkibUiEnvelope(env) {
      if (!env || !Array.isArray(env.actions)) return null;
      var isEn = String(env.lang || '').toLowerCase() === 'en';
      var faces = Number(env.faces_detected) || 0;
      var catalogEn = {
        identify_face: { label: 'Identify Registered Face', sub: 'Match detected faces against registered archive records', prompt: 'Identify registered faces in this image.' },
        restore_face: { label: 'Restore Face', sub: 'Restore blurry facial clarity while preserving original identity', prompt: 'Restore facial clarity in this image using mode face_restore and show before & after comparison.' },
        restore_photo: { label: 'Restore & Enhance Photograph', sub: 'Sharpen, denoise, and improve clarity with before & after comparison', prompt: 'Restore and enhance the last uploaded photograph, and show before & after comparison.' },
        check_auth: { label: 'Check Authenticity & AI Signs', sub: 'Analyze authenticity, metadata, tampering, or AI-generation signs', prompt: 'Check the authenticity of this image and analyze any signs of editing or AI generation.' },
        assess_quality: { label: 'Assess Image Quality', sub: 'Inspect resolution, lighting, blur, and image clarity', prompt: 'Assess the resolution, lighting, blur, and overall quality of this image.' }
      };
      var catalogMs = {
        identify_face: { label: 'Kenal Pasti Wajah Berdaftar', sub: 'Padankan wajah dengan rekod arkib berdaftar', prompt: 'Kenal pasti wajah berdaftar dalam gambar ini.' },
        restore_face: { label: 'Pulihara Wajah (Pemulihan Wajah)', sub: 'Pulihkan kejelasan wajah kabur sambil mengekalkan identiti asal', prompt: 'Pulihkan kejelasan wajah dalam gambar ini menggunakan mode face_restore dan paparkan perbandingan sebelum & selepas.' },
        restore_photo: { label: 'Pulihara & Tingkatkan Kualiti Foto', sub: 'Tajamkan dan tingkatkan kejelasan foto serta bandingkan sebelum & selepas', prompt: 'Pulihkan dan tingkatkan kualiti foto yang dimuat naik serta paparkan perbandingan sebelum dan selepas.' },
        check_auth: { label: 'Semak Ketulenan & Tanda AI', sub: 'Analisis ketulenan gambar, metadata, atau tanda janaan AI', prompt: 'Semak ketulenan gambar ini dan analisis sebarang tanda suntingan atau AI.' },
        assess_quality: { label: 'Nilai Kualiti Imej', sub: 'Semak resolusi, pencahayaan, dan tahap kejelasan foto', prompt: 'Nilai kualiti resolusi, pencahayaan, dan kejelasan gambar ini.' }
      };
      var cat = isEn ? catalogEn : catalogMs;
      var out = [];
      for (var i = 0; i < env.actions.length; i++) {
        var act = String(env.actions[i] || '').trim();
        if ((act === 'identify_face' || act === 'restore_face') && faces <= 0) continue;
        var def = cat[act];
        if (!def) continue;
        out.push({ key: String(out.length + 1), actionId: act, label: def.label, sub: def.sub, prompt: def.prompt });
      }
      return out.length ? { isEn: isEn, choices: out } : null;
    }

    // Smart Context-Aware shadcn Questionnaire (independent pass so async ROI/Metrics cards always trigger it!)
    var allTurnNodes = Array.prototype.slice.call(document.querySelectorAll('main .agent-turn, main [data-testid*="message"]'));
    var curPathNorm = String(window.location.pathname || '').replace(/\/+$/, '');
    var assignedConvMatch = curPathNorm.match(/^\/c\/(?!new$)([a-zA-Z0-9_-]+)/);
    var assignedConvId = assignedConvMatch ? assignedConvMatch[1] : '';
    document.querySelectorAll('.arkib-reply-box, .agent-turn .markdown.prose.message-content').forEach(function (box) {
      if (box.closest('#rf-admin-stage') || box.closest('#ac-drawer')) return;
      if (box.classList.contains('result-streaming') || box.classList.contains('submitting')) return;
      // Avoid duplicate or re-mounting after user dismissed/ran an action on THIS specific message
      var msgWrap = box.closest('[data-testid*="message"], .message-render, .agent-turn, article, .group') || box;
      var sduiEnvelope = extractArkibUiEnvelope(box, msgWrap);
      var embeddedConsentToken = extractArkibConsentToken(box, msgWrap);
      stripArkibHiddenCommentsFromDom(box);
      if (msgWrap.querySelector('.sh-q-inline') || msgWrap.getAttribute('data-arkib-q-closed') === '1' || window.__arkibClosedQNodes.has(msgWrap)) return;
      var txt = (box.innerText || '').replace(/<!--\s*ARKIB_(?:UI|CONSENT):[\s\S]*?-->/gi, '').trim();
      if (txt.length < 18) return;
      var turnIdx = allTurnNodes.indexOf(msgWrap);
      var msgNodeId = msgWrap.getAttribute('data-message-id') || msgWrap.id || ('turn_' + (turnIdx >= 0 ? turnIdx : 'x'));
      var msgDismissKey = assignedConvId ? ('arkibClosedQ_v2:' + assignedConvId + ':' + msgNodeId) : '';
      if (msgDismissKey) {
        try {
          if ((window.__arkibClosedQ && window.__arkibClosedQ[msgDismissKey]) || sessionStorage.getItem(msgDismissKey) === '1') {
            msgWrap.setAttribute('data-arkib-q-closed', '1');
            window.__arkibClosedQNodes.add(msgWrap);
            return;
          }
        } catch (_) {}
      }
      // Never show image-tool follow-ups on pure text translations, guest face cards, or chats with no images
      var isGuestConsentNotice = /This guest session may check whether a face matches|Sesi tetamu ini boleh menyemak sama ada wajah sepadan/i.test(txt);
      if (isGuestConsentNotice && !msgWrap.querySelector('.arkib-guest-consent-wrap')) {
        var isEnConsent = /This guest session may check/i.test(txt);
        var cWrap = document.createElement('div');
        cWrap.className = 'arkib-guest-consent-wrap';
        if (embeddedConsentToken) cWrap.setAttribute('data-arkib-consent-token', embeddedConsentToken);
        cWrap.style.cssText = 'margin-top:10px;display:flex;flex-direction:column;gap:8px;';
        var cBtn = document.createElement('button');
        cBtn.type = 'button';
        cBtn.className = 'sh-q-btn-submit arkib-guest-consent-btn';
        cBtn.setAttribute('data-arkib-guest-consent', '1');
        cBtn.setAttribute('data-arkib-consent-lang', isEnConsent ? 'en' : 'bm');
        if (embeddedConsentToken) cBtn.setAttribute('data-arkib-consent-token', embeddedConsentToken);
        cBtn.style.cssText = 'align-self:flex-start;padding:7px 14px;font-size:13px;';
        cBtn.textContent = isEnConsent ? 'I Consent — Check Face Match' : 'Saya Bersetuju — Semak Padanan Wajah';
        var cRes = document.createElement('div');
        cRes.className = 'arkib-guest-consent-result';
        cRes.style.cssText = 'display:none;padding:10px 12px;border-radius:8px;border:1px solid rgba(128,128,128,0.28);font-size:13px;line-height:1.55;white-space:pre-wrap;';
        cWrap.appendChild(cBtn);
        cWrap.appendChild(cRes);
        box.appendChild(cWrap);
        hydrateGuestConsentFromCache(cWrap, cBtn, cRes, msgWrap, isEnConsent);
      } else if (isGuestConsentNotice && embeddedConsentToken) {
        var existingCWrap = msgWrap.querySelector('.arkib-guest-consent-wrap');
        var existingCBtn = msgWrap.querySelector('.arkib-guest-consent-btn');
        if (existingCWrap && !existingCWrap.getAttribute('data-arkib-consent-token')) {
          existingCWrap.setAttribute('data-arkib-consent-token', embeddedConsentToken);
        }
        if (existingCBtn && !existingCBtn.getAttribute('data-arkib-consent-token')) {
          existingCBtn.setAttribute('data-arkib-consent-token', embeddedConsentToken);
        }
      }
      // Render clickable quick-action chips for zero-face non-human image descriptions in standard chat replies
      // Guard: NEVER mount a second chip row on the outer message box when `.arkib-guest-consent-wrap` /
      // `.arkib-guest-consent-result` or `.arkib-zerof-actions` already owns them!
      if (!box.getAttribute('data-arkib-zero-face-enhanced')
        && !box.querySelector('.arkib-guest-consent-wrap, .arkib-guest-consent-result, .arkib-zerof-actions')
        && /(?:No Human Face Detected|Tiada Wajah Manusia Dikesan)/i.test(txt)
        && /(?:What would you like to do with this image\?|Apa yang anda ingin lakukan dengan gambar ini\?)/i.test(txt)) {
        box.setAttribute('data-arkib-zero-face-enhanced', '1');
        var zfIsEn = /No Human Face Detected|What would you like to do with this image\?/i.test(txt);
        var parsedLabels = [];
        box.querySelectorAll('h3, h4, p').forEach(function (hEl) {
          var ht = (hEl.textContent || '').trim();
          if (/^(?:What would you like to do with this image\?|Apa yang anda ingin lakukan dengan gambar ini\?)$/i.test(ht)) {
            hEl.style.display = 'none';
            var n1 = hEl.nextElementSibling;
            if (n1 && (n1.tagName === 'OL' || n1.tagName === 'UL')) {
              n1.querySelectorAll('li').forEach(function (li) {
                var st = li.querySelector('strong');
                var lbl = st ? (st.textContent || '').trim() : (li.textContent || '').split('—')[0].trim();
                if (lbl) parsedLabels.push(lbl);
              });
              n1.style.display = 'none';
              var n2 = n1.nextElementSibling;
              if (n2 && n2.tagName === 'P' && /custom question|soalan tersuai/i.test(n2.textContent || '')) {
                n2.style.display = 'none';
              }
            }
          }
        });
        if (parsedLabels.length) {
          var zfWrap = buildZeroFaceActionChips(zfIsEn, parsedLabels);
          var zfCardKey = computeArkibInlineCardKey(msgWrap, box, 'zf');
          zfWrap.setAttribute('data-arkib-card-key', zfCardKey);
          box.appendChild(zfWrap);
          rehydrateArkibInlineResultsStack(zfWrap, getArkibConvIdFromLocation(), zfCardKey, 'arkib-zerof-action-result');
        }
      }
      // Compact 2-column / horizontal-row photo gallery layout with stacked caption & collapsible Tags (N) toggle
      if (!box.getAttribute('data-arkib-gallery-enhanced') && /^(Public Archive Photos|All Stored Photos|Matching Profile Photos|Foto Arkib Awam|Semua Foto Tersimpan|Foto Profil Sepadan)\s*[—-]/im.test(txt)) {
        var galParas = Array.prototype.slice.call(box.querySelectorAll('p')).filter(function (p) {
          return !!p.querySelector('img[src*="/public/profile-photo/"], img[src*="/staff/profile-photo/"]');
        });
        if (galParas.length >= 1) {
          box.setAttribute('data-arkib-gallery-enhanced', '1');
          var isBmGal = /^(Foto Arkib Awam|Semua Foto Tersimpan|Foto Profil Sepadan)\s*[—-]/im.test(txt);
          var grid = document.createElement('div');
          grid.className = 'arkib-photo-grid';
          galParas[0].parentNode.insertBefore(grid, galParas[0]);
          galParas.forEach(function (p) {
            var img = p.querySelector('img[src*="/public/profile-photo/"], img[src*="/staff/profile-photo/"]');
            if (!img) return;
            var card = document.createElement('div');
            card.className = 'arkib-photo-row';
            var thumbWrap = document.createElement('div');
            thumbWrap.className = 'arkib-photo-thumb';
            thumbWrap.appendChild(img);

            // Extract tag pills (<code>) and clean caption text separately so Tags never sit inline with caption
            var tagTexts = [];
            Array.prototype.slice.call(p.querySelectorAll('code')).forEach(function (cEl) {
              var tv = (cEl.textContent || '').trim();
              if (tv) tagTexts.push(tv);
              cEl.remove();
            });
            Array.prototype.slice.call(p.querySelectorAll('strong, b')).forEach(function (sEl) {
              var st = (sEl.textContent || '').trim();
              if (/^Tags?:?$/i.test(st)) sEl.remove();
            });
            var captionText = (p.textContent || '').replace(/\s+/g, ' ').trim();

            var bodyWrap = document.createElement('div');
            bodyWrap.className = 'arkib-photo-body';

            var capEl = document.createElement('div');
            if (captionText) {
              capEl.className = 'arkib-photo-caption';
              capEl.textContent = captionText;
            } else {
              capEl.className = 'arkib-photo-caption arkib-photo-muted';
              capEl.textContent = tagTexts.length
                ? (isBmGal ? 'Tiada kapsyen lagi' : 'No caption yet')
                : (isBmGal ? 'Foto arkib tersimpan' : 'Stored archive photo');
            }
            bodyWrap.appendChild(capEl);

            if (tagTexts.length) {
              var tagsWrap = document.createElement('div');
              tagsWrap.className = 'arkib-photo-tags-wrap';

              var toggleBtn = document.createElement('button');
              toggleBtn.type = 'button';
              toggleBtn.className = 'arkib-photo-tags-toggle';
              toggleBtn.setAttribute('aria-expanded', 'false');
              toggleBtn.innerHTML =
                '<span>' + (isBmGal ? 'Tag' : 'Tags') + ' (' + tagTexts.length + ')</span>' +
                '<span class="arkib-photo-chevron" aria-hidden="true">▾</span>';

              var drawer = document.createElement('div');
              drawer.className = 'arkib-photo-tags-drawer';
              tagTexts.forEach(function (tStr) {
                var pill = document.createElement('span');
                pill.className = 'arkib-photo-tag-pill';
                pill.textContent = tStr;
                drawer.appendChild(pill);
              });

              toggleBtn.onclick = function () {
                var open = !drawer.classList.contains('is-open');
                drawer.classList.toggle('is-open', open);
                toggleBtn.classList.toggle('is-open', open);
                toggleBtn.setAttribute('aria-expanded', open ? 'true' : 'false');
              };

              tagsWrap.appendChild(toggleBtn);
              tagsWrap.appendChild(drawer);
              bodyWrap.appendChild(tagsWrap);
            } else {
              var noTagEl = document.createElement('div');
              noTagEl.className = 'arkib-photo-no-tags';
              noTagEl.textContent = isBmGal ? 'Tiada tag lagi' : 'No tags yet';
              bodyWrap.appendChild(noTagEl);
            }

            card.appendChild(thumbWrap);
            card.appendChild(bodyWrap);
            grid.appendChild(card);
            p.remove();
          });
        }
      }

      var isGuestRestrictedCard = isGuestConsentNotice || /AV-\d{4}-\d{4}|GST-FR-[A-Z0-9]+|Identiti:\s*Terhad|Identity:\s*Restricted|Status:\s*(Tidak dibenarkan|Not permitted|Padanan mungkin|Possible match|Tiada padanan|No match|Kualiti rendah|Low quality|Tidak tersedia|Not available)/i.test(txt);
      var isErrorOrMissingAttachmentReply = /Please attach an image or document first|Please attach an image first|Attach an image first|Attach a photo containing|Attach a document, then send|Sila lampirkan (?:imej|gambar)(?: atau dokumen)? terlebih dahulu|Lampirkan (?:imej|gambar|foto|dokumen) terlebih dahulu|No Human Face Detected|Tiada Wajah Manusia Dikesan|Please include a name, event, or place|Sila nyatakan nama, peristiwa, atau tempat|Something went wrong|Request timed out|Visual analysis failed|Analisis visual gagal|HTTP\s+[45]\d\d/i.test(txt);
      if (isErrorOrMissingAttachmentReply && !sduiEnvelope) return;
      var isProfileDisambig = !isGuestRestrictedCard && /Multiple (?:public archive|enrolled) profiles matched|Beberapa profil (?:arkib awam|berdaftar) sepadan/i.test(txt);
      var isWelcomeCard = !isGuestRestrictedCard && !isProfileDisambig && /\bArkibVision\b/i.test(txt) && /(?:What would you like help with today\?|Apakah yang boleh saya bantu hari ini\?)/i.test(txt);
      var isDisclosedPublicArchiveCard = !isGuestRestrictedCard && !isProfileDisambig && !isWelcomeCard && /Public Archive Profile|Profil Arkib Awam|Public Archive Match|Padanan Arkib Awam/i.test(txt);
      var isStaffProfileCard = !isGuestRestrictedCard && !isProfileDisambig && !isWelcomeCard && !isDisclosedPublicArchiveCard && /Registered Face Match\s*[—-]|Padanan Wajah Berdaftar\s*[—-]|Staff Profile Record\s*[—-]|Rekod Profil Kakitangan\s*[—-]/i.test(txt);
      var isPureTranslate = /Glossary Locks|Indonesian leakage|kebocoran Indonesia|terjemahan rasmi/i.test(txt);
      var chatHasImage = !!document.querySelector('main img[src*="/images/"], main img[src*="/uploads/"], main img[src*="/media/"], main img[src*="/api/files/"], main img[src^="blob:"], main img[src^="data:image/"]');
      var sduiSpec = (!isGuestRestrictedCard && !isWelcomeCard && !isProfileDisambig && !isDisclosedPublicArchiveCard && !isStaffProfileCard && !box.querySelector('.arkib-zerof-actions'))
        ? buildChoicesFromArkibUiEnvelope(sduiEnvelope)
        : null;
      if (isGuestRestrictedCard || isPureTranslate || (!chatHasImage && !sduiSpec && !isWelcomeCard && !isProfileDisambig && !isDisclosedPublicArchiveCard && !isStaffProfileCard)) return;
      var isSceneSignEnhanced = /Isolated Signboard ROI|Scene Photo Preserved|Original Quality Preserved|Cropped Signboard ROI|papan tanda/i.test(txt) || !!box.querySelector('[data-a2ui-signboard-card="1"]');
      var isGeneralEnhanced = /Before\s*·\s*Original|After\s*·\s*Enhanced|Sebelum\s*·\s*Asal|Selepas\s*·\s*Dipertingkat|Pemulihan imej selesai|Conservation & Integrity/i.test(txt) || !!box.querySelector('[data-a2ui-ba-grid="1"]');
      var isForensicReply = /fraud_risk|Forensic Verdict|Verdict:\s*(LOW|MEDIUM|HIGH)|Error Level Analysis|\bELA\b|Copy-Move|Double JPEG|Skor Ketulenan|C2PA Manifest/i.test(txt);
      var hasOcrText = /\b(Teks Jawi|Transkripsi Rumi|Bacaan Penuh|OCR|transkripsi|manuskrip|papan tanda|teks yang dikesan|document|manuscript|signboard|letter|certificate)\b/i.test(txt);
      var txtNoUnknownTag = txt.replace(/\[Unknown word[^\]]*\]/gi, '');
      var turnFullText = ((msgWrap && msgWrap.textContent) || '') + '\n' + txt;
      var noFacesDetected = /\b(no faces? detected|0 face\(s\) detected|0 faces detected|tiada wajah dikesan|0 wajah dikesan|no human face detected|tiada wajah manusia dikesan)\b/i.test(turnFullText);
      var hasPositiveFaceTrace = /\b([1-9]\d*\s*(?:face\(s\)|faces?|wajah)\s*(?:detected|dikesan)|(?:faces_detected|detected_faces)\s*[:=]\s*[1-9]\d*)\b/i.test(turnFullText);
      var txtNoNegatedHuman = txtNoUnknownTag
        .replace(/\bmuka\s+surat\b/gi, '')
        .replace(/\b(clock|watch|dial|building|rock|cliff|mountain|coin|north|south|east|west|front|back|outer|inner|flat)\s+faces?\b/gi, '')
        .replace(/\b(?:no|without|tiada|bukan|tanpa)\s+(?:visible\s+|human\s+|clear\s+|detected\s+|any\s+|sebarang\s+|seorang\s+)?(?:person|people|man|woman|men|women|boy|girl|child|human|humans|face|faces|portrait|potret|figure|figures|group|individu|orang|lelaki|wanita|kanak-kanak|wajah|tokoh)\b/gi, '');
      var hasHumanTextCue = /\b(person|people|man|woman|men|women|boy|girl|child|human|face|faces|selfie|group(?:\s+photo)?|portrait|figure|figures|tokoh|potret|individu|orang|lelaki|wanita|kanak-kanak|wajah|Padanan Wajah Berdaftar)\b/i.test(txtNoNegatedHuman);
      var hasExplicitPersonCue = /\b(person|people|man|woman|men|women|boy|girl|child|portrait|selfie|group|tokoh|potret|individu|orang|lelaki|wanita)\b/i.test(txtNoNegatedHuman);
      var isAnimal = /\b(cat|kitten|dog|puppy|bird|animal|pet|kucing|anjing|haiwan)\b/i.test(txtNoUnknownTag);
      var isObjectScene = /\b(car|motorcycle|building|house|street|landscape|scenery|architecture|tree|flower|food|object|toy|kereta|motosikal|bangunan|jalan|landskap|pemandangan|seni bina|senibina|objek)\b/i.test(txtNoUnknownTag);
      var hasPositiveHumanEvidence = !noFacesDetected && !isAnimal && (hasPositiveFaceTrace || (hasHumanTextCue && (!isObjectScene || hasExplicitPersonCue)));
      var isHuman = hasPositiveHumanEvidence && !hasOcrText;
      var hasHumanOrObj = isHuman || isAnimal || isObjectScene || (!hasOcrText && /\b(photo|foto|image|gambar|blurry|kabur)\b/i.test(txtNoUnknownTag));
      if (!isForensicReply && (sduiSpec || isWelcomeCard || isProfileDisambig || isDisclosedPublicArchiveCard || isStaffProfileCard || isSceneSignEnhanced || isGeneralEnhanced || hasOcrText || hasHumanOrObj)) {
        var qChoices = [];
        var qIsEn = false;
        var qTitleOverride = '';
        var qDescOverride = '';
        var detectConvIsEn = function () {
          var bmRe = /\b(siapa|terangkan|jelaskan|huraikan|imej|gambar|foto|apakah|apa ini|ringkaskan|analisis|bahasa melayu|tulisan|kenal pasti|maklumat|cari rekod|pulihkan|tajamkan|baca|wajah|orang ini|lelaki ini|wanita ini|individu ini|semak|tiada|dikesan|adalah|merupakan|dengan|dan|yang|dalam|pada|untuk|ini|itu|sebanyak|sebuah|seorang|papan tanda|dokumen|manuskrip|kualiti|ketulenan|tanda|suntingan)\b/gi;
          var enRe = /\b(who|describe|explain|what|summarize|identify|check|restore|enhance|sharpen|read|image|photo|picture|face|faces|detected|the|this|that|with|and|from|shows|depicts|appears|visible|building|architecture|scene|background|quality|authenticity|original|document|manuscript|text|signboard|light|color|colour)\b/gi;
          var up = '';
          try {
            var allMsgs = Array.prototype.slice.call(document.querySelectorAll('[data-testid="message-item"], .agent-turn, .user-turn'));
            var mIdx = allMsgs.indexOf(msgWrap);
            if (mIdx === -1 && msgWrap && msgWrap.closest) {
              var mWrapItem = msgWrap.closest('[data-testid="message-item"]');
              if (mWrapItem) mIdx = allMsgs.indexOf(mWrapItem);
            }
            for (var mi = mIdx - 1; mi >= 0; mi--) {
              var mEl = allMsgs[mi];
              if (mEl.classList.contains('agent-turn') || mEl.querySelector('.agent-turn')) continue;
              var mt = (mEl.textContent || '').trim();
              if (mt && mt.length < 2000) { up = mt; break; }
            }
          } catch (_) {}
          var upLow = String(up || '').trim().toLowerCase();
          if (upLow) {
            var upBm = (upLow.match(bmRe) || []).length;
            var upEn = (upLow.match(enRe) || []).length;
            if (upBm > upEn) return false;
            if (upEn > upBm) return true;
          }
          var rtLow = String(txtNoUnknownTag || '').trim().toLowerCase();
          var rtBm = (rtLow.match(bmRe) || []).length;
          var rtEn = (rtLow.match(enRe) || []).length;
          if (rtBm > rtEn) return false;
          if (rtEn > rtBm) return true;
          return false;
        };
        if (sduiSpec) {
          // Server-Driven UI (SDUI) contract takes deterministic precedence over DOM heuristics
          qIsEn = sduiSpec.isEn;
          qChoices = sduiSpec.choices;
        } else if (isWelcomeCard) {
          qIsEn = /What would you like help with today\?/i.test(txt);
          qTitleOverride = qIsEn ? 'Get Started' : 'Mula di Sini';
          qDescOverride = qIsEn ? 'Choose a guide to see how each feature works:' : 'Pilih panduan ciri yang ingin anda cuba:';
          if (qIsEn) {
            qChoices = [
              { key: '1', label: 'How to search public archive records', sub: 'Find historical people, places, documents, and events', prompt: 'How to search public archive records' },
              { key: '2', label: 'How to read Jawi text and scanned documents', sub: 'Upload an image or PDF to read and convert Jawi to Rumi', prompt: 'How to read Jawi text and scanned documents' },
              { key: '3', label: 'How to translate documents into Bahasa Malaysia', sub: 'Extract text from files and translate it into Bahasa Malaysia', prompt: 'How to translate documents into Bahasa Malaysia' },
              { key: '4', label: 'How to restore or check archival photos', sub: 'Sharpen old photos and check public figures in historical photos', prompt: 'How to restore or check archival photos' }
            ];
          } else {
            qChoices = [
              { key: '1', label: 'Cara mencari rekod arkib awam', sub: 'Cari profil tokoh, tempat, dokumen, dan peristiwa sejarah', prompt: 'Cara mencari rekod arkib awam' },
              { key: '2', label: 'Cara membaca teks Jawi dan dokumen imbasan', sub: 'Muat naik gambar atau PDF untuk dibaca dan dirumikan', prompt: 'Cara membaca teks Jawi dan dokumen imbasan' },
              { key: '3', label: 'Cara menterjemah dokumen ke Bahasa Malaysia', sub: 'Keluarkan teks daripada fail dan terjemah ke Bahasa Malaysia', prompt: 'Cara menterjemah dokumen ke Bahasa Malaysia' },
              { key: '4', label: 'Cara memulihkan atau mengecam foto arkib', sub: 'Tajamkan foto lama dan semak tokoh dalam foto bersejarah', prompt: 'Cara memulihkan atau mengecam foto arkib' }
            ];
          }
        } else if (isProfileDisambig) {
          qIsEn = /Multiple (?:public archive|enrolled) profiles matched/i.test(txt);
          var matchedNames = [];
          box.querySelectorAll('li').forEach(function (li) {
            var nm = (li.textContent || '').trim();
            if (nm && matchedNames.indexOf(nm) === -1) matchedNames.push(nm);
          });
          if (matchedNames.length < 2) return;
          qTitleOverride = qIsEn ? 'Select a Profile' : 'Pilih Profil';
          qDescOverride = qIsEn ? 'Choose which profile you want to view:' : 'Pilih profil yang ingin anda lihat:';
          qChoices = matchedNames.slice(0, 9).map(function (nm, idx) {
            return {
              key: String(idx + 1),
              label: nm,
              sub: qIsEn ? ('View profile for ' + nm) : ('Lihat profil bagi ' + nm),
              prompt: (qIsEn ? 'who is ' : 'siapa ') + nm
            };
          });
        } else if (isDisclosedPublicArchiveCard) {
          qIsEn = /Public Archive (Profile|Match)/i.test(txt);
          var pubNameMatch = txt.match(/(?:Name|Nama):\s*([^\n]+)/i);
          var pubName = (pubNameMatch && pubNameMatch[1] ? pubNameMatch[1].trim() : (qIsEn ? 'this public archive profile' : 'profil arkib awam ini'));
          qDescOverride = qIsEn ? 'Choose a public archive follow-up action:' : 'Pilih tindakan susulan arkib awam:';
          if (qIsEn) {
            qChoices = [
              { key: '1', label: 'Search Related Archive Records', sub: 'Find public archive items linked to this profile', prompt: 'Search related public archive records for ' + pubName + '.' },
              { key: '2', label: 'Summarize Public Profile', sub: 'Generate a concise summary of the public details', prompt: 'Summarize the public archive profile for ' + pubName + '.' },
              { key: '3', label: 'Prepare Archival Citation', sub: 'Format a ready-to-use citation for this public record', prompt: 'Prepare an archival citation for ' + pubName + '.' },
              { key: '4', label: 'Request Curator Verification', sub: 'View steps to verify official records with archive staff', prompt: 'How can I request curator verification for ' + pubName + '?' },
              { key: '5', label: 'View All Public Photos', sub: 'Show all guest-approved public archive photos for this profile', prompt: 'View all public photos of ' + pubName + '.' }
            ];
          } else {
            qChoices = [
              { key: '1', label: 'Cari Rekod Arkib Berkaitan', sub: 'Cari bahan arkib awam yang berkaitan dengan profil ini', prompt: 'Cari rekod arkib awam berkaitan ' + pubName + '.' },
              { key: '2', label: 'Ringkaskan Profil Awam', sub: 'Jana ringkasan padat berdasarkan maklumat awam', prompt: 'Ringkaskan profil arkib awam bagi ' + pubName + '.' },
              { key: '3', label: 'Sediakan Petikan Arkib', sub: 'Formatkan petikan rujukan untuk rekod arkib awam ini', prompt: 'Sediakan petikan arkib bagi ' + pubName + '.' },
              { key: '4', label: 'Mohon Pengesahan Kurator', sub: 'Dapatkan langkah pengesahan rasmi bersama kakitangan arkib', prompt: 'Bagaimanakah saya boleh memohon pengesahan kurator bagi ' + pubName + '?' },
              { key: '5', label: 'Lihat Semua Foto Awam', sub: 'Papar semua foto arkib awam yang diluluskan untuk tetamu', prompt: 'Lihat semua foto awam bagi ' + pubName + '.' }
            ];
          }
        } else if (isStaffProfileCard) {
          qIsEn = /Registered Face Match|Staff Profile Record/i.test(txt);
          var staffNameMatch = txt.match(/(?:Registered Face Match|Padanan Wajah Berdaftar|Staff Profile Record|Rekod Profil Kakitangan)\s*[—-]\s*([^\n]+)/i);
          var staffName = (staffNameMatch && staffNameMatch[1] ? staffNameMatch[1].trim() : (qIsEn ? 'this profile' : 'profil ini'));
          qDescOverride = qIsEn ? 'Choose a staff profile action:' : 'Pilih tindakan susulan kakitangan:';
          if (qIsEn) {
            qChoices = [
              { key: '1', label: 'Search Linked Documents & Locations', sub: 'Find archival documents and locations associated with this profile', prompt: 'Search linked archival documents and locations for ' + staffName + '.' },
              { key: '2', label: 'Manage Profile & Reference Photos', sub: 'Open Admin Portal (People) to edit fields, visibility, or photos', action: 'open_admin_people', prompt: '' },
              { key: '3', label: 'Match Against a New Photo', sub: 'Verify another uploaded photo against this profile record', prompt: 'I want to match a new photo against ' + staffName + '.' },
              { key: '4', label: 'Generate Internal Profile Summary', sub: 'Draft a concise staff summary of this profile record', prompt: 'Generate an internal staff profile summary for ' + staffName + '.' },
              { key: '5', label: 'View All Stored Photos', sub: 'Show all stored reference photos with captions and tags', prompt: 'Show all stored photos of ' + staffName + '.' }
            ];
          } else {
            qChoices = [
              { key: '1', label: 'Cari Dokumen & Lokasi Berkaitan', sub: 'Cari dokumen arkib dan lokasi yang berkait dengan profil ini', prompt: 'Cari dokumen arkib dan lokasi berkaitan ' + staffName + '.' },
              { key: '2', label: 'Urus Profil & Foto Rujukan', sub: 'Buka Portal Admin (Individu) untuk sunting butiran, keterlihatan, atau foto', action: 'open_admin_people', prompt: '' },
              { key: '3', label: 'Padankan Dengan Foto Baharu', sub: 'Muat naik foto lain untuk semakan terhadap rekod profil ini', prompt: 'Saya ingin memadankan foto baharu dengan profil ' + staffName + '.' },
              { key: '4', label: 'Jana Ringkasan Profil Dalaman', sub: 'Sediakan ringkasan kakitangan bagi rekod profil ini', prompt: 'Jana ringkasan profil kakitangan bagi ' + staffName + '.' },
              { key: '5', label: 'Lihat Semua Foto Tersimpan', sub: 'Papar semua foto rujukan tersimpan beserta kapsyen dan tag', prompt: 'Lihat semua foto tersimpan bagi ' + staffName + '.' }
            ];
          }
        } else if (isSceneSignEnhanced) {
          qIsEn = detectConvIsEn();
          if (qIsEn) {
            qChoices = [
              { key: '1', label: 'Read Signboard Text (Jawi & Rumi DBP)', sub: 'Extract and verify Jawi and Rumi DBP text from the signboard', prompt: 'Read and transcribe all Jawi and Rumi text on the signboard in this image using DBP spelling.' },
              { key: '2', label: (!hasPositiveHumanEvidence || noFacesDetected) ? 'Restore & Enhance Photograph' : 'Identify Person / Object in Image', sub: (!hasPositiveHumanEvidence || noFacesDetected) ? 'Sharpen and improve photo clarity with before & after comparison' : 'Identify people or objects from the archive directory', prompt: (!hasPositiveHumanEvidence || noFacesDetected) ? 'Restore and enhance the last uploaded photograph, and show before & after comparison.' : 'Identify the people or objects visible in this image.' },
              { key: '3', label: 'Check Authenticity & AI Signs', sub: 'Analyze authenticity, metadata, tampering, or AI-generation signs', prompt: 'Check the authenticity of this image and analyze any signs of editing or AI generation.' },
              { key: '4', label: 'Assess Image Quality', sub: 'Inspect resolution, lighting, blur, and image clarity', prompt: 'Assess the resolution, lighting, blur, and overall quality of this image.' }
            ];
          } else {
            qChoices = [
              { key: '1', label: 'Baca Teks Papan Tanda (Jawi & Rumi DBP)', sub: 'Ekstrak dan sahkan tulisan Jawi serta Rumi DBP daripada papan tanda', prompt: 'Baca dan transkripsikan semua tulisan Jawi dan Rumi pada papan tanda dalam gambar ini mengikut ejaan DBP.' },
              { key: '2', label: (!hasPositiveHumanEvidence || noFacesDetected) ? 'Pulihara & Tingkatkan Kualiti Foto' : 'Cam Individu / Objek dalam Gambar', sub: (!hasPositiveHumanEvidence || noFacesDetected) ? 'Tajamkan dan tingkatkan kejelasan foto serta bandingkan sebelum & selepas' : 'Kenal pasti individu atau objek daripada direktori arkib', prompt: (!hasPositiveHumanEvidence || noFacesDetected) ? 'Pulihkan dan tingkatkan kualiti foto yang dimuat naik serta paparkan perbandingan sebelum dan selepas.' : 'Kenal pasti individu atau objek yang kelihatan dalam gambar ini.' },
              { key: '3', label: 'Semak Ketulenan & Tanda AI', sub: 'Analisis ketulenan gambar, metadata, atau tanda janaan AI', prompt: 'Semak ketulenan gambar ini dan analisis sebarang tanda suntingan atau AI.' },
              { key: '4', label: 'Nilai Kualiti Imej', sub: 'Semak resolusi, pencahayaan, dan tahap kejelasan foto', prompt: 'Nilai kualiti resolusi, pencahayaan, dan kejelasan gambar ini.' }
            ];
          }
        } else if (isGeneralEnhanced) {
          qIsEn = detectConvIsEn();
          var fullMsgTxt = ((msgWrap && msgWrap.textContent) || '') + '\n' + txt;
          var isExplicitNonTextPhoto = /tiada teks dominan|foto\s*\/\s*visual/i.test(fullMsgTxt);
          var enhancedHasText = !isExplicitNonTextPhoto && (/Dokumen\s*\/\s*Teks|sedia untuk OCR|manuscript|jawi_manuscript|signboard/i.test(fullMsgTxt) || hasOcrText);
          if (enhancedHasText) {
            qChoices = qIsEn ? [
              { key: '1', label: 'Read & Transcribe Text (OCR / Jawi)', sub: 'Run Rumi or Jawi DBP text recognition on the restored image', prompt: 'Read and transcribe all text in this image using DBP spelling.' },
              { key: '2', label: 'Sharpen Further (AI Super-Resolution 4×)', sub: 'Increase resolution and detail for still-blurry images', prompt: 'Sharpen the last image using AI Super-Resolution (4x) for maximum clarity.' },
              { key: '3', label: 'Check Authenticity & AI Signs', sub: 'Check image authenticity, metadata, or AI editing signs', prompt: 'Check the authenticity and AI signs on this image.' }
            ] : [
              { key: '1', label: 'Baca & Transkripsikan Teks (OCR / Jawi)', sub: 'Jalankan pengecaman teks Rumi atau Jawi DBP pada imej yang dipulihkan', prompt: 'Baca dan transkripsikan semua teks dalam gambar ini mengikut ejaan DBP.' },
              { key: '2', label: 'Tajamkan Lagi (AI Super-Resolution 4×)', sub: 'Besarkan resolusi dan perincian bagi imej yang masih kabur', prompt: 'Tajamkan imej terakhir dengan AI Super-Resolution (4×) untuk ketajaman maksimum.' },
              { key: '3', label: 'Semak Ketulenan & Tanda AI', sub: 'Semak ketulenan imej, metadata, atau sebarang suntingan AI', prompt: 'Semak ketulenan dan tanda AI pada imej ini.' }
            ];
          } else {
            qChoices = qIsEn ? [
              { key: '1', label: 'Sharpen Further (AI Super-Resolution 4×)', sub: 'Increase resolution and detail for still-blurry images', prompt: 'Sharpen the last image using AI Super-Resolution (4x) for maximum clarity.' },
              { key: '2', label: 'Check Authenticity & AI Signs', sub: 'Check image authenticity, metadata, or AI editing signs', prompt: 'Check the authenticity and AI signs on this image.' },
              { key: '3', label: 'Describe This Image', sub: 'Describe the subject, visual details, and context of this image', prompt: 'Describe this image in detail.' }
            ] : [
              { key: '1', label: 'Tajamkan Lagi (AI Super-Resolution 4×)', sub: 'Besarkan resolusi dan perincian bagi imej yang masih kabur', prompt: 'Tajamkan imej terakhir dengan AI Super-Resolution (4×) untuk ketajaman maksimum.' },
              { key: '2', label: 'Semak Ketulenan & Tanda AI', sub: 'Semak ketulenan imej, metadata, atau sebarang suntingan AI', prompt: 'Semak ketulenan dan tanda AI pada imej ini.' },
              { key: '3', label: 'Terangkan Imej Ini', sub: 'Huraikan subjek, perincian visual, dan konteks imej ini', prompt: 'Terangkan imej ini secara terperinci.' }
            ];
          }
        } else if (hasOcrText && hasHumanOrObj) {
          qIsEn = detectConvIsEn();
          if (noFacesDetected || !hasPositiveHumanEvidence) {
            qChoices = qIsEn ? [
              { key: '1', label: 'Restore & Enhance Photograph', sub: 'Improve image clarity and compare before & after', prompt: 'Restore and enhance the last uploaded photograph, and show before & after comparison.' },
              { key: '2', label: 'Check Authenticity & AI Signs', sub: 'Detect any manipulation, editing, or AI generation', prompt: 'Check the authenticity of this image and analyze any signs of editing or AI generation.' },
              { key: '3', label: 'Assess Image Quality', sub: 'Inspect resolution, lighting, and damage level', prompt: 'Assess the resolution, lighting, blur, and overall quality of this image.' }
            ] : [
              { key: '1', label: 'Pulihara & Tingkatkan Kualiti Foto', sub: 'Tingkatkan kejelasan gambar dan bandingkan sebelum & selepas', prompt: 'Pulihkan dan tingkatkan kualiti foto yang dimuat naik serta paparkan perbandingan sebelum dan selepas.' },
              { key: '2', label: 'Semak Ketulenan & Tanda AI', sub: 'Kesan sebarang manipulasi, suntingan, atau janaan AI', prompt: 'Semak ketulenan gambar ini dan analisis sebarang tanda suntingan atau AI.' },
              { key: '3', label: 'Nilai Kualiti Imej', sub: 'Semak resolusi, pencahayaan, dan tahap kejelasan foto', prompt: 'Nilai kualiti resolusi, pencahayaan, dan kejelasan gambar ini.' }
            ];
          } else {
            // Both text + human/object -> suggest ALL
            qChoices = qIsEn ? [
              { key: '1', label: 'Identify Person / Object in Archive', sub: 'Identify people or objects from the archive directory', prompt: 'Identify the people or objects in this image from the archive directory.' },
              { key: '2', label: 'Restore & Enhance Photograph', sub: 'Improve image clarity and compare before & after', prompt: 'Restore and enhance the last uploaded photograph, and show before & after comparison.' },
              { key: '3', label: 'Check Authenticity & AI Signs', sub: 'Detect any manipulation, editing, or AI generation', prompt: 'Check the authenticity of this image and analyze any signs of editing or AI generation.' },
              { key: '4', label: 'Assess Image Quality', sub: 'Inspect resolution, lighting, and damage level', prompt: 'Assess the resolution, lighting, and damage level of this image.' }
            ] : [
              { key: '1', label: 'Cam Individu / Objek dalam Arkib', sub: 'Kenal pasti individu atau objek daripada direktori arkib', prompt: 'Kenal pasti individu atau objek dalam gambar ini daripada direktori arkib.' },
              { key: '2', label: 'Pulihara Imej Teks / Wajah / Objek', sub: 'Tingkatkan kejelasan gambar dan bandingkan sebelum & selepas', prompt: 'Pulihkan dan tingkatkan kualiti gambar ini serta paparkan perbandingan sebelum dan selepas.' },
              { key: '3', label: 'Semak Ketulenan & Tanda AI', sub: 'Kesan sebarang manipulasi, suntingan, atau janaan AI', prompt: 'Semak ketulenan gambar ini dan analisis sebarang tanda suntingan atau AI.' },
              { key: '4', label: 'Nilai Kualiti & Kerosakan Imej', sub: 'Semak resolusi, pencahayaan, dan tahap kerosakan imej', prompt: 'Nilai kualiti resolusi, pencahayaan, dan tahap kerosakan gambar ini.' }
            ];
          }
        } else if (hasOcrText) {
          qIsEn = detectConvIsEn();
          // Text-only image (OCR/HTR already done) -> enhance text image, translate DBP, check originality/AI, image quality
          qChoices = qIsEn ? [
            { key: '1', label: 'Restore Text / Manuscript Image', sub: 'Flatten lighting & sharpen writing for reading and OCR', prompt: 'Enhance this Jawi manuscript for reading and OCR' },
            { key: '2', label: 'Translate / Verify Bahasa Malaysia (DBP)', sub: 'Translate or verify spelling against Malaysia DBP standards', prompt: 'Translate or verify this text against standard Bahasa Malaysia (DBP).' },
            { key: '3', label: 'Check Authenticity & AI Signs', sub: 'Check document authenticity, metadata, or AI editing signs', prompt: 'Check the authenticity of this document/image and analyze any signs of editing or AI generation.' },
            { key: '4', label: 'Assess Document Quality & Damage', sub: 'Assess fading, tearing, mold, aging, and conservation steps', prompt: 'Assess the damage, image quality, and conservation recommendations for this document.' }
          ] : [
            { key: '1', label: 'Pulihara Imej Teks / Manuskrip', sub: 'Ratakan pencahayaan & tajamkan tulisan untuk bacaan dan OCR', prompt: 'Enhance this Jawi manuscript for reading and OCR' },
            { key: '2', label: 'Terjemah / Semak Bahasa Melayu (DBP)', sub: 'Terjemahkan atau sahkan ejaan mengikut piawaian DBP Malaysia', prompt: 'Terjemahkan atau semak teks ini mengikut piawaian Bahasa Melayu DBP Malaysia.' },
            { key: '3', label: 'Semak Ketulenan & Tanda AI', sub: 'Semak ketulenan dokumen, metadata, atau sebarang suntingan AI', prompt: 'Semak ketulenan dokumen/gambar ini dan analisis sebarang tanda suntingan atau AI.' },
            { key: '4', label: 'Nilai Kualiti & Kerosakan Dokumen', sub: 'Nilai tahap pudar, koyak, kulat, penuaan, dan cadangan pemuliharaan', prompt: 'Nilai tahap kerosakan, kualiti imej, dan cadangan pemuliharaan bagi dokumen ini.' }
          ];
        } else if (isHuman) {
          qIsEn = detectConvIsEn();
          // Human portrait/photo (faces_detected > 0) -> identify registered face, restore face, authenticity, quality
          qChoices = qIsEn ? [
            { key: '1', label: 'Identify Registered Face', sub: 'Match detected faces against registered archive records', prompt: 'Identify registered faces in this image.' },
            { key: '2', label: 'Restore Face', sub: 'Restore blurry facial clarity while preserving original identity', prompt: 'Restore facial clarity in this image using mode face_restore and show before & after comparison.' },
            { key: '3', label: 'Check Authenticity & AI Signs', sub: 'Analyze authenticity, metadata, tampering, or AI-generation signs', prompt: 'Check the authenticity of this image and analyze any signs of editing or AI generation.' },
            { key: '4', label: 'Assess Image Quality', sub: 'Inspect resolution, lighting, blur, and image clarity', prompt: 'Assess the resolution, lighting, blur, and overall quality of this image.' }
          ] : [
            { key: '1', label: 'Kenal Pasti Wajah Berdaftar', sub: 'Padankan wajah dengan rekod arkib berdaftar', prompt: 'Kenal pasti wajah berdaftar dalam gambar ini.' },
            { key: '2', label: 'Pulihara Wajah (Pemulihan Wajah)', sub: 'Pulihkan kejelasan wajah kabur sambil mengekalkan identiti asal', prompt: 'Pulihkan kejelasan wajah dalam gambar ini menggunakan mode face_restore dan paparkan perbandingan sebelum & selepas.' },
            { key: '3', label: 'Semak Ketulenan & Tanda AI', sub: 'Analisis ketulenan gambar, metadata, atau tanda janaan AI', prompt: 'Semak ketulenan gambar ini dan analisis sebarang tanda suntingan atau AI.' },
            { key: '4', label: 'Nilai Kualiti Imej', sub: 'Semak resolusi, pencahayaan, dan tahap kejelasan foto', prompt: 'Nilai kualiti resolusi, pencahayaan, dan kejelasan gambar ini.' }
          ];
        } else {
          qIsEn = detectConvIsEn();
          // No faces detected / animal / object / general photo -> hide face-only actions
          qChoices = qIsEn ? [
            { key: '1', label: 'Restore & Enhance Photograph', sub: 'Sharpen, denoise, and improve clarity with before & after comparison', prompt: 'Restore and enhance the last uploaded photograph, and show before & after comparison.' },
            { key: '2', label: 'Check Authenticity & AI Signs', sub: 'Analyze authenticity, metadata, tampering, or AI-generation signs', prompt: 'Check the authenticity of this image and analyze any signs of editing or AI generation.' },
            { key: '3', label: 'Assess Image Quality', sub: 'Inspect resolution, lighting, blur, and image clarity', prompt: 'Assess the resolution, lighting, blur, and overall quality of this image.' }
          ] : [
            { key: '1', label: 'Pulihara & Tingkatkan Kualiti Foto', sub: 'Tajamkan dan tingkatkan kejelasan foto serta bandingkan sebelum & selepas', prompt: 'Pulihkan dan tingkatkan kualiti foto yang dimuat naik serta paparkan perbandingan sebelum dan selepas.' },
            { key: '2', label: 'Semak Ketulenan & Tanda AI', sub: 'Analisis ketulenan gambar, metadata, atau tanda janaan AI', prompt: 'Semak ketulenan gambar ini dan analisis sebarang tanda suntingan atau AI.' },
            { key: '3', label: 'Nilai Kualiti Imej', sub: 'Semak resolusi, pencahayaan, dan tahap kejelasan foto', prompt: 'Nilai kualiti resolusi, pencahayaan, dan kejelasan gambar ini.' }
          ];
        }
        var qBox = document.createElement('div');
        qBox.className = 'sh-q-root sh-q-inline';
        qBox.style.cssText = 'margin:10px 0 0 0;padding:12px 14px;box-shadow:none;';
        var sel = 0;
        var qTitleTxt = qTitleOverride || (qIsEn ? 'Next Steps' : 'Langkah Seterusnya');
        var qDescTxt = qDescOverride || (qIsEn ? 'Choose a follow-up action for this image:' : 'Pilih tindakan susulan yang sesuai untuk gambar ini:');
        var qSubmitTxt = isWelcomeCard ? (qIsEn ? 'Send' : 'Hantar') : (qIsEn ? 'Run Action' : 'Jalankan Tindakan');
        // Avoid double-rendering the backend's plain-text Next Steps list when the interactive card mounts
        if (isDisclosedPublicArchiveCard || isStaffProfileCard) {
          box.querySelectorAll('p, h3, h4').forEach(function (pEl) {
            var pt = (pEl.textContent || '').trim();
            if (/^(Next Steps|Langkah Seterusnya)$/i.test(pt)) {
              pEl.style.display = 'none';
              var nxt = pEl.nextElementSibling;
              if (nxt && (nxt.tagName === 'OL' || nxt.tagName === 'UL')) nxt.style.display = 'none';
            }
          });
        }
        qBox.innerHTML =
          '<div class="sh-q-header">' +
          '<div><h4 class="sh-q-title">' + qTitleTxt + '</h4><p class="sh-q-desc">' + qDescTxt + '</p></div>' +
          '</div>' +
          '<fieldset class="sh-q-choices">' +
          qChoices.map(function (o, i) {
            return '<button type="button" class="sh-q-choice' + (i === 0 ? ' is-selected' : '') + '" data-iq-idx="' + i + '" role="radio" aria-checked="' + (i === 0 ? 'true' : 'false') + '">' +
              '<span class="sh-q-radio"></span>' +
              '<span class="sh-q-choice-text"><span class="sh-q-choice-label">' + o.label + '</span><span class="sh-q-choice-sub">' + o.sub + '</span></span>' +
              '<kbd class="sh-q-shortcut">' + o.key + '</kbd>' +
              '</button>';
          }).join('') +
          '</fieldset>' +
          '<div class="sh-q-footer">' +
          '<button type="button" class="sh-q-btn-submit" data-iq-submit="1">' + qSubmitTxt + '</button>' +
          '</div>';
        function closeQBoxSmoothly(targetBox, targetWrap, dismissKey) {
          if (!targetBox || targetBox.dataset.arkibClosing === '1') return;
          targetBox.dataset.arkibClosing = '1';
          if (targetWrap) {
            targetWrap.setAttribute('data-arkib-q-closed', '1');
            try { if (window.__arkibClosedQNodes) window.__arkibClosedQNodes.add(targetWrap); } catch (_) {}
          }
          // Re-check current assigned conversation ID (LibreChat may have transitioned /c/new -> /c/<id>)
          var effKey = dismissKey;
          if (!effKey && targetWrap) {
            var pNow = String(window.location.pathname || '').replace(/\/+$/, '');
            var cm = pNow.match(/^\/c\/(?!new$)([a-zA-Z0-9_-]+)/);
            if (cm) {
              var allT = Array.prototype.slice.call(document.querySelectorAll('main .agent-turn, main [data-testid*="message"]'));
              var ti = allT.indexOf(targetWrap);
              var nid = targetWrap.getAttribute('data-message-id') || targetWrap.id || ('turn_' + (ti >= 0 ? ti : 'x'));
              effKey = 'arkibClosedQ_v2:' + cm[1] + ':' + nid;
            }
          }
          if (effKey) {
            try {
              window.__arkibClosedQ = window.__arkibClosedQ || {};
              window.__arkibClosedQ[effKey] = true;
              sessionStorage.setItem(effKey, '1');
            } catch (_) {}
          }
          try {
            targetBox.style.maxHeight = targetBox.scrollHeight + 'px';
            void targetBox.offsetHeight;
            targetBox.classList.add('sh-q-closing');
          } catch (_) {}
          setTimeout(function () {
            try { targetBox.style.display = 'none'; targetBox.remove(); } catch (_) {}
          }, 210);
        }
        qBox.setAttribute('data-arkib-dismiss-key', msgDismissKey);
        if (!window.__arkibComposerCloseHooked) {
          window.__arkibComposerCloseHooked = true;
          var collapseAllOpenQ = function () {
            document.querySelectorAll('.sh-q-root.sh-q-inline:not(.sh-q-closing)').forEach(function (qb) {
              var mw = qb.closest('[data-testid*="message"], .message-render, .agent-turn, article, .group');
              var dk = qb.getAttribute('data-arkib-dismiss-key') || '';
              closeQBoxSmoothly(qb, mw, dk);
            });
          };
          document.addEventListener('submit', function (ev) {
            if (ev.target && ev.target.closest && ev.target.closest('main form')) collapseAllOpenQ();
          }, true);
          document.addEventListener('keydown', function (ev) {
            if (ev.key === 'Enter' && !ev.shiftKey && ev.target && ev.target.closest && ev.target.closest('main form')) {
              collapseAllOpenQ();
            }
          }, true);
        }
        var isImageFollowupCard = !isWelcomeCard && !isProfileDisambig && !isDisclosedPublicArchiveCard && !isStaffProfileCard;
        var qCardKey = computeArkibInlineCardKey(msgWrap, box, 'q');
        qBox.setAttribute('data-arkib-card-key', qCardKey);
        async function runImageFollowupInline(choice) {
          if (qBox.getAttribute('data-arkib-q-busy') === '1') return;
          qBox.setAttribute('data-arkib-q-busy', '1');
          var submitBtn = qBox.querySelector('[data-iq-submit]');
          var choiceBtns = Array.prototype.slice.call(qBox.querySelectorAll('[data-iq-idx]'));
          if (submitBtn) {
            submitBtn.disabled = true;
            submitBtn.textContent = qIsEn ? 'Running…' : 'Menjalankan…';
          }
          choiceBtns.forEach(function (b) {
            b.disabled = true;
            b.style.opacity = '0.55';
            b.style.cursor = 'not-allowed';
          });
          ensureArkibConsentPulseStyle();
          var actionKey = normalizeArkibActionKey(choice);
          var resBox = getOrCreateArkibActionPanel(qBox, actionKey, 'arkib-q-action-result');
          var escHtml = function (s) {
            return String(s || '')
              .replace(/&/g, '&amp;')
              .replace(/</g, '&lt;')
              .replace(/>/g, '&gt;')
              .replace(/"/g, '&quot;')
              .replace(/'/g, '&#39;');
          };
          var lbl = choice.label || (qIsEn ? 'Action' : 'Tindakan');
          function showInlineErr(msg) {
            resBox.style.display = 'block';
            resBox.style.borderColor = 'rgba(239, 68, 68, 0.5)';
            resBox.style.background = 'rgba(239, 68, 68, 0.08)';
            resBox.style.color = '#fca5a5';
            resBox.innerHTML =
              '<div style="font-weight:600;font-size:13px;margin-bottom:4px;">' +
                escHtml(qIsEn ? 'Action failed' : 'Tindakan gagal') +
              '</div>' +
              '<div style="font-size:12px;line-height:1.45;">' + escHtml(msg) + '</div>';
          }
          var startedAt = Date.now();
          function renderInlineLoading(elapsedSec) {
            resBox.style.display = 'block';
            resBox.style.borderColor = 'rgba(148, 163, 184, 0.35)';
            resBox.style.background = 'rgba(148, 163, 184, 0.06)';
            resBox.style.color = '';
            var titleTxt = qIsEn
              ? ('Running "' + lbl + '"… (' + elapsedSec + 's)')
              : ('Menjalankan "' + lbl + '"… (' + elapsedSec + 's)');
            var subTxt = qIsEn
              ? 'Processing the last uploaded photograph on ArkibVision server. Please wait…'
              : 'Memproses foto terakhir yang dimuat naik di pelayan ArkibVision. Sila tunggu…';
            resBox.innerHTML =
              '<div style="display:flex;align-items:center;gap:8px;font-weight:600;font-size:13px;margin-bottom:4px;">' +
                '<span style="width:8px;height:8px;border-radius:999px;background:#38bdf8;display:inline-block;flex-shrink:0;animation:arkibConsentPulse 1.2s ease-in-out infinite;"></span>' +
                '<span>' + escHtml(titleTxt) + '</span>' +
              '</div>' +
              '<div style="font-size:12px;opacity:0.8;line-height:1.45;">' + escHtml(subTxt) + '</div>';
          }
          renderInlineLoading(0);
          var progressTimer = setInterval(function () {
            var sec = Math.max(1, Math.floor((Date.now() - startedAt) / 1000));
            renderInlineLoading(sec);
          }, 1000);
          var abortCtrl = (typeof AbortController === 'function') ? new AbortController() : null;
          var timeoutId = setTimeout(function () {
            if (abortCtrl) abortCtrl.abort();
          }, 120000);
          try {
            var dataUri = await extractLastUploadedImageDataUri(abortCtrl ? abortCtrl.signal : undefined);
            if (!dataUri) {
              showInlineErr(qIsEn
                ? 'No uploaded image was found in this conversation. Please re-attach the photo and try again.'
                : 'Tiada imej muat naik ditemui dalam perbualan ini. Sila lampirkan semula foto dan cuba lagi.');
              return;
            }
            var parts = [
              { type: 'text', text: choice.prompt },
              { type: 'image_url', image_url: { url: dataUri } }
            ];
            var apiOrigin = (window.__arkibShared && window.__arkibShared.API_ORIGIN) ||
              (window.location.protocol + '//' + window.location.hostname + ':8005');
            var reqHeaders = {
              'Content-Type': 'application/json',
              'X-Arkib-Guest-Consent': 'true',
              'X-Arkib-Consent-Version': 'v1'
            };
            if (embeddedConsentToken) {
              reqHeaders['X-Arkib-Consent-Token'] = embeddedConsentToken;
            }
            var r = await fetch(apiOrigin + '/v1/chat/completions', {
              method: 'POST',
              credentials: 'include',
              signal: abortCtrl ? abortCtrl.signal : undefined,
              headers: reqHeaders,
              body: JSON.stringify({
                model: 'arkib-orchestrator',
                stream: false,
                messages: [{ role: 'user', content: parts }]
              })
            });
            if (!r.ok) {
              throw new Error('ArkibVision server returned HTTP ' + r.status);
            }
            var rawBody = await r.text();
            var j = null;
            try {
              j = rawBody ? JSON.parse(rawBody) : null;
            } catch (_parseErr) {
              throw new Error(qIsEn ? 'Unexpected non-JSON response from server.' : 'Respons tidak sah daripada pelayan.');
            }
            var replyTxt = (j && j.choices && j.choices[0] && j.choices[0].message && j.choices[0].message.content) || '';
            if (!replyTxt.trim()) {
              throw new Error(qIsEn ? 'Empty response from server.' : 'Jawapan kosong daripada pelayan.');
            }
            var elapsedTotal = Math.max(1, Math.round((Date.now() - startedAt) / 1000));
            renderArkibCompletedActionPanel(resBox, lbl, elapsedTotal, replyTxt);
            saveArkibInlineActionResult(getArkibConvIdFromLocation(), qCardKey, {
              actionKey: actionKey,
              title: lbl,
              elapsedSec: elapsedTotal,
              rawMarkdown: replyTxt,
              lang: qIsEn ? 'en' : 'bm'
            });
          } catch (err) {
            var isTimeout = !!(err && err.name === 'AbortError');
            var errMsg = isTimeout
              ? (qIsEn
                  ? 'Request timed out while processing the photograph. Please try again.'
                  : 'Permintaan melebihi had masa semasa memproses foto. Sila cuba lagi.')
              : ((err && err.message) ? err.message : String(err || 'Unknown error'));
            showInlineErr(errMsg);
          } finally {
            clearInterval(progressTimer);
            clearTimeout(timeoutId);
            qBox.removeAttribute('data-arkib-q-busy');
            if (submitBtn) {
              submitBtn.disabled = false;
              submitBtn.textContent = qSubmitTxt;
            }
            choiceBtns.forEach(function (b) {
              b.disabled = false;
              b.style.opacity = '';
              b.style.cursor = 'pointer';
            });
          }
        }
        function runQChoice(choice) {
          if (!choice || qBox.dataset.arkibClosing === '1' || qBox.getAttribute('data-arkib-q-busy') === '1') return;
          if (choice.action === 'open_admin_people') {
            var sBtn = qBox.querySelector('[data-iq-submit]');
            if (sBtn) sBtn.disabled = true;
            closeQBoxSmoothly(qBox, msgWrap, msgDismissKey);
            state.tab = 'people';
            openAdmin();
            return;
          }
          if (isImageFollowupCard && choice.prompt) {
            runImageFollowupInline(choice);
            return;
          }
          var submitBtn = qBox.querySelector('[data-iq-submit]');
          if (submitBtn) submitBtn.disabled = true;
          closeQBoxSmoothly(qBox, msgWrap, msgDismissKey);
          if (choice.prompt) shDispatchPrompt(choice.prompt, false);
        }
        qBox.querySelectorAll('[data-iq-idx]').forEach(function (b) {
          b.onclick = function () {
            sel = parseInt(b.getAttribute('data-iq-idx'), 10);
            qBox.querySelectorAll('[data-iq-idx]').forEach(function (el) {
              var on = parseInt(el.getAttribute('data-iq-idx'), 10) === sel;
              el.classList.toggle('is-selected', on);
              el.setAttribute('aria-checked', on ? 'true' : 'false');
            });
          };
          b.ondblclick = function () {
            sel = parseInt(b.getAttribute('data-iq-idx'), 10);
            runQChoice(qChoices[sel]);
          };
        });
        qBox.addEventListener('keydown', function (ev) {
          if (ev.key === 'Enter') {
            ev.preventDefault();
            runQChoice(qChoices[sel]);
          } else if (/^[1-9]$/.test(ev.key)) {
            var idx = parseInt(ev.key, 10) - 1;
            if (qChoices[idx]) {
              ev.preventDefault();
              sel = idx;
              runQChoice(qChoices[sel]);
            }
          }
        });
        qBox.querySelector('[data-iq-submit]').onclick = function () {
          runQChoice(qChoices[sel]);
        };
        box.appendChild(qBox);
        if (isImageFollowupCard) {
          rehydrateArkibInlineResultsStack(qBox, getArkibConvIdFromLocation(), qCardKey, 'arkib-q-action-result');
        }
        void msgWrap;
      }
    });
  }

  // ─── Chat Composer Jawi Virtual Keyboard (between Voice & Send button) ─────
  function setComposerTextareaValue(ta, val, cursorPos) {
    if (!ta) return;
    if (ta.tagName === 'TEXTAREA' || ta.tagName === 'INPUT') {
      var proto = ta.tagName === 'TEXTAREA' ? window.HTMLTextAreaElement.prototype : window.HTMLInputElement.prototype;
      var desc = Object.getOwnPropertyDescriptor(proto, 'value');
      if (desc && desc.set) desc.set.call(ta, val);
      else ta.value = val;
      ta.dispatchEvent(new Event('input', { bubbles: true }));
      ta.focus();
      if (typeof cursorPos === 'number' && typeof ta.setSelectionRange === 'function') {
        try { ta.setSelectionRange(cursorPos, cursorPos); } catch (e) {}
      }
    } else if (ta.isContentEditable) {
      ta.textContent = val;
      ta.dispatchEvent(new Event('input', { bubbles: true }));
      ta.focus();
    }
  }

  function ensureComposerJawiPopover() {
    var pop = document.getElementById('arkib-composer-jawi-pop');
    if (pop) return pop;
    var jawiSpecial = { 'چ': 1, 'ڠ': 1, 'ڤ': 1, 'ݢ': 1, 'ۏ': 1, 'ڽ': 1 };
    var jawiRows = [
      ['ا', 'ب', 'ت', 'ة', 'ث', 'ج', 'چ', 'ح', 'خ', 'د', 'ذ', 'ر', 'ز'],
      ['س', 'ش', 'ص', 'ض', 'ط', 'ظ', 'ع', 'غ', 'ڠ', 'ف', 'ڤ', 'ق', 'ک', 'ݢ'],
      ['ل', 'م', 'ن', 'و', 'ۏ', 'ه', 'ء', 'ي', 'ى', 'ڽ']
    ];
    var rowsHtml = jawiRows.map(function (row, idx) {
      var btns = '';
      if (idx === 0) {
        // In RTL, placing Padam first puts it visually immediately to the RIGHT of Alif (ا)
        btns += '<button type="button" class="a2ui-jawi-key arkib-ck-key arkib-ck-bksp" data-ck-act="bksp" title="Padam satu huruf">⌫</button>';
      }
      btns += row.map(function (ch) {
        var sp = jawiSpecial[ch] ? ' data-sp="1"' : '';
        return '<button type="button" class="a2ui-jawi-key arkib-ck-key" data-ck-ch="' + ch + '"' + sp + ' title="Sisip ' + ch + '">' + ch + '</button>';
      }).join('');
      return '<div class="arkib-ck-row" style="display:flex;flex-wrap:nowrap;gap:4px;justify-content:center;direction:rtl;width:100%">' + btns + '</div>';
    }).join('') +
      '<div style="display:flex;justify-content:center;margin-top:2px;width:100%">' +
      '<button type="button" class="a2ui-jawi-key arkib-ck-key arkib-ck-space" data-ck-ch=" " title="Ruang">Ruang</button>' +
      '</div>';

    var savedScale = 1.10;
    try {
      var rawSc = parseFloat(localStorage.getItem('arkib_jawi_kbd_scale') || '1.10');
      if (Number.isFinite(rawSc) && rawSc >= 0.85 && rawSc <= 1.55) savedScale = rawSc;
    } catch (e) {}

    pop = document.createElement('div');
    pop.id = 'arkib-composer-jawi-pop';
    pop.className = 'a2ui-jawi-card';
    pop.style.cssText = 'width:100%;max-width:768px;margin:8px auto 4px;display:none;flex-direction:column;gap:8px;padding:10px 12px;border-radius:12px;border:1px solid;transition:max-width 120ms ease';
    pop.innerHTML =
      '<div style="display:flex;align-items:center;justify-content:space-between;gap:10px">' +
      '<span style="font-size:13px;font-weight:600">Papan Kekunci Jawi</span>' +
      '<div style="display:inline-flex;align-items:center;gap:6px">' +
      '<button type="button" id="arkib-ck-dec" class="a2ui-jawi-btn" title="Kecilkan papan kekunci" style="padding:2px 9px;font-size:13px;font-weight:600">−</button>' +
      '<span id="arkib-ck-scale-lbl" style="font-size:11.5px;opacity:0.75;min-width:36px;text-align:center;font-variant-numeric:tabular-nums"></span>' +
      '<button type="button" id="arkib-ck-inc" class="a2ui-jawi-btn" title="Besarkan papan kekunci" style="padding:2px 9px;font-size:13px;font-weight:600">+</button>' +
      '<button type="button" id="arkib-ck-close" class="a2ui-jawi-btn" title="Tutup" style="padding:2px 8px;font-size:12px">×</button>' +
      '</div>' +
      '</div>' +
      '<div style="display:flex;flex-direction:column;gap:5px;width:100%">' + rowsHtml + '</div>';

    function applyKbdScale(sc) {
      savedScale = Math.max(0.85, Math.min(1.55, Math.round(sc * 100) / 100));
      try { localStorage.setItem('arkib_jawi_kbd_scale', String(savedScale)); } catch (e) {}
      var lbl = pop.querySelector('#arkib-ck-scale-lbl');
      if (lbl) lbl.textContent = Math.round(savedScale * 100) + '%';
      pop.style.maxWidth = Math.round(700 * savedScale) + 'px';
      var keyFont = Math.round(17 * savedScale);
      var keyH = Math.round(36 * savedScale);
      var actFont = Math.round(12.5 * savedScale);
      pop.querySelectorAll('.arkib-ck-key').forEach(function (k) {
        if (k.classList.contains('arkib-ck-space')) {
          k.style.width = '52%';
          k.style.minWidth = '180px';
          k.style.height = Math.round(32 * savedScale) + 'px';
          k.style.fontSize = actFont + 'px';
          k.style.fontFamily = 'inherit';
        } else if (k.classList.contains('arkib-ck-bksp')) {
          k.style.flex = '1.35 1 0';
          k.style.minWidth = '0';
          k.style.height = keyH + 'px';
          k.style.padding = '0 4px';
          k.style.fontSize = Math.round(15 * savedScale) + 'px';
          k.style.fontFamily = 'inherit';
        } else {
          k.style.flex = '1 1 0';
          k.style.minWidth = '0';
          k.style.height = keyH + 'px';
          k.style.padding = '0';
          k.style.fontSize = keyFont + 'px';
        }
      });
    }
    applyKbdScale(savedScale);

    pop.querySelector('#arkib-ck-dec').onclick = function () { applyKbdScale(savedScale - 0.10); };
    pop.querySelector('#arkib-ck-inc').onclick = function () { applyKbdScale(savedScale + 0.10); };
    pop.querySelector('#arkib-ck-close').onclick = function () {
      pop.style.display = 'none';
      var b = document.getElementById('arkib-composer-jawi-btn');
      if (b) b.setAttribute('aria-pressed', 'false');
    };

    var activeJawiInput = null;
    document.addEventListener('focusin', function (e) {
      var t = e.target;
      if (!t) return;
      if (
        (t.getAttribute && t.getAttribute('data-jawi-review-input') === '1') ||
        t.id === 'prompt-textarea' ||
        (t.tagName === 'TEXTAREA' && t.closest && t.closest('form'))
      ) {
        activeJawiInput = t;
      }
    }, true);

    function getPromptTa() {
      if (activeJawiInput && document.body.contains(activeJawiInput)) {
        return activeJawiInput;
      }
      return document.querySelector('#prompt-textarea, form textarea[data-testid="text-input"], form textarea');
    }

    pop.querySelectorAll('[data-ck-ch]').forEach(function (btn) {
      btn.onmousedown = function (e) { e.preventDefault(); };
      btn.onclick = function () {
        var ta = getPromptTa();
        if (!ta) return;
        var ch = btn.getAttribute('data-ck-ch') || '';
        var cur = ta.value != null ? String(ta.value) : (ta.textContent || '');
        var s = typeof ta.selectionStart === 'number' ? ta.selectionStart : cur.length;
        var en = typeof ta.selectionEnd === 'number' ? ta.selectionEnd : cur.length;
        setComposerTextareaValue(ta, cur.slice(0, s) + ch + cur.slice(en), s + ch.length);
      };
    });
    pop.querySelectorAll('[data-ck-act]').forEach(function (btn) {
      btn.onmousedown = function (e) { e.preventDefault(); };
      btn.onclick = function () {
        var ta = getPromptTa();
        if (!ta) return;
        var act = btn.getAttribute('data-ck-act');
        var cur = ta.value != null ? String(ta.value) : (ta.textContent || '');
        if (act === 'clear') {
          setComposerTextareaValue(ta, '', 0);
          return;
        }
        if (act === 'bksp') {
          var s = typeof ta.selectionStart === 'number' ? ta.selectionStart : cur.length;
          var en = typeof ta.selectionEnd === 'number' ? ta.selectionEnd : cur.length;
          if (s !== en) setComposerTextareaValue(ta, cur.slice(0, s) + cur.slice(en), s);
          else if (s > 0) setComposerTextareaValue(ta, cur.slice(0, s - 1) + cur.slice(en), s - 1);
        }
      };
    });
    return pop;
  }

  function mountComposerJawiKeyboard() {
    var form = document.querySelector('main form') || document.querySelector('form');
    if (!form || form.closest('#rf-admin-stage') || form.closest('#ac-drawer')) return;
    var sendBtn = form.querySelector('button[data-testid="send-button"], button[aria-label*="Send"], button[type="submit"]');
    if (!sendBtn || !sendBtn.parentNode) return;
    if (document.getElementById('arkib-composer-jawi-btn')) return;

    var btn = document.createElement('button');
    btn.type = 'button';
    btn.id = 'arkib-composer-jawi-btn';
    btn.setAttribute('aria-label', 'Papan Kekunci Jawi');
    btn.setAttribute('aria-pressed', 'false');
    btn.title = 'Papan Kekunci Jawi (DBP)';
    btn.className = 'flex h-9 w-9 items-center justify-center rounded-full transition-colors';
    btn.style.cssText = 'background:transparent;border:0;cursor:pointer;color:inherit;flex-shrink:0;margin-right:2px';
    btn.innerHTML =
      '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' +
      '<rect x="2" y="4" width="20" height="16" rx="2"/>' +
      '<path d="M6 8h.01M10 8h.01M14 8h.01M18 8h.01M8 12h.01M12 12h.01M16 12h.01M7 16h10"/>' +
      '</svg>';
    btn.onmouseenter = function () { btn.style.background = 'rgba(128,128,128,0.16)'; };
    btn.onmouseleave = function () { btn.style.background = 'transparent'; };
    btn.onclick = function () {
      var pop = ensureComposerJawiPopover();
      // Dock directly under the chat text box (form) so it never covers messages above
      if (form.parentNode && pop.parentNode !== form.parentNode) {
        if (form.nextSibling) form.parentNode.insertBefore(pop, form.nextSibling);
        else form.parentNode.appendChild(pop);
      }
      var open = pop.style.display === 'none' || !pop.style.display;
      pop.style.display = open ? 'flex' : 'none';
      btn.setAttribute('aria-pressed', open ? 'true' : 'false');
    };

    // Place right between Voice (mic) and Send button
    var sendWrap = sendBtn.parentNode;
    if (sendWrap && sendWrap.childElementCount === 1 && sendWrap.parentNode && sendWrap.parentNode.tagName === 'DIV') {
      sendWrap.parentNode.insertBefore(btn, sendWrap);
    } else {
      sendBtn.parentNode.insertBefore(btn, sendBtn);
    }
  }

  function enhanceHumanReviewWordTables() {
    var tables = document.querySelectorAll(DOM_SELECTORS.reviewTableCandidates);
    for (var i = 0; i < tables.length; i++) {
      var tbl = tables[i];
      if (tbl.getAttribute('data-arkib-review-enhanced') === '1') continue;
      if (tbl.closest('#rf-admin-stage') || tbl.closest('#ac-drawer')) continue;
      var ths = tbl.querySelectorAll('thead th');
      if (ths.length < 3) continue;
      var h0 = (ths[0].textContent || '').trim();
      var h1 = (ths[1].textContent || '').trim();
      var h2 = (ths[2].textContent || '').trim();
      if (!/Bacaan OCR/i.test(h0) || !/Cadangan Jawi/i.test(h1) || !/Cadangan Rumi/i.test(h2)) continue;

      var mdContainer = tbl.closest(DOM_SELECTORS.markdownMessage);
      var rows = tbl.querySelectorAll('tbody tr');
      if (rows.length === 0) continue;

      // Wait briefly while streaming emits Semakan Perkataan rows matching the main table's
      // `[Unknown word - needs human]` count — but never deadlock permanently if counts differ
      // (e.g. when a Jawi token expands into multiple Rumi words or duplicates are deduplicated).
      if (mdContainer) {
        var expectedUnk = 0;
        var prevTbls = mdContainer.querySelectorAll('table');
        for (var pt = 0; pt < prevTbls.length; pt++) {
          if (prevTbls[pt] === tbl) continue;
          var matches = (prevTbls[pt].textContent || '').match(/\[Unknown word - needs human\]/g);
          if (matches) expectedUnk += matches.length;
        }
        if (expectedUnk > 0 && rows.length < expectedUnk) {
          var firstSeen = parseInt(tbl.getAttribute('data-arkib-first-seen') || '0', 10);
          var nowMs = Date.now();
          if (!firstSeen) {
            tbl.setAttribute('data-arkib-first-seen', String(nowMs));
            setTimeout(enhanceHumanReviewWordTables, 1600);
            continue;
          }
          if (nowMs - firstSeen < 1500) {
            continue;
          }
        }
      }

      tbl.setAttribute('data-arkib-review-enhanced', '1');

      // Add 4th header column: Tindakan
      var headRow = tbl.querySelector('thead tr');
      if (headRow && headRow.children.length === 3) {
        var thAct = document.createElement('th');
        thAct.textContent = 'Tindakan';
        thAct.style.cssText = 'text-align:right;white-space:nowrap';
        headRow.appendChild(thAct);
      }

      // Collect per-row guess labels first so we can upgrade every `[Unknown word - needs human]`
      // in both the main table and Bacaan Rumi blockquote into a visible red guess badge!
      var rowGuesses = [];
      for (var g = 0; g < rows.length; g++) {
        var gTds = rows[g].querySelectorAll('td');
        var gRaw = gTds[0] ? (gTds[0].textContent || '').trim() : '';
        var gRumi = gTds[2] ? (gTds[2].textContent || '').trim() : '';
        if (gRumi === '—' || gRumi === '-') gRumi = '';
        // Never leak raw Jawi/Arabic script into the Rumi column red badge
        var cleanGuess = (gRumi && !/[\u0600-\u06FF\u0750-\u077F]/.test(gRumi)) ? gRumi : 'semak';
        rowGuesses.push({ rawOcr: gRaw, guessLabel: cleanGuess });
      }

      function upgradeUnknownMarkersInRoot(rootEl) {
        if (!rootEl) return;
        var marker = '[Unknown word - needs human]';
        var slotIdx = 0;
        var walker = document.createTreeWalker(rootEl, NodeFilter.SHOW_TEXT);
        var textNodes = [];
        var tn;
        while ((tn = walker.nextNode())) {
          if (tn.nodeValue && tn.nodeValue.indexOf(marker) !== -1) textNodes.push(tn);
        }
        if (textNodes.length > 0 && rootEl.tagName === 'BLOCKQUOTE') {
          rootEl.setAttribute('dir', 'ltr');
          rootEl.style.direction = 'ltr';
          rootEl.style.textAlign = 'left';
        }
        for (var ni = 0; ni < textNodes.length; ni++) {
          var node = textNodes[ni];
          var parts = node.nodeValue.split(marker);
          if (parts.length < 2) continue;
          var frag = document.createDocumentFragment();
          for (var pi = 0; pi < parts.length; pi++) {
            if (parts[pi]) frag.appendChild(document.createTextNode(parts[pi]));
            if (pi < parts.length - 1) {
              var meta = rowGuesses[slotIdx] || { guessLabel: 'semak' };
              var slot = document.createElement('span');
              slot.className = 'arkib-review-slot';
              slot.setAttribute('dir', 'ltr');
              slot.style.unicodeBidi = 'isolate';
              slot.setAttribute('data-arkib-unk-slot', String(slotIdx));
              var redBadge = document.createElement('span');
              redBadge.className = 'arkib-unk-badge';
              redBadge.setAttribute('dir', 'auto');
              redBadge.style.unicodeBidi = 'isolate';
              redBadge.textContent = meta.guessLabel;
              redBadge.title = 'Cadangan belum disahkan — semak di jadual bawah';
              slot.appendChild(redBadge);
              frag.appendChild(slot);
              slotIdx++;
            }
          }
          if (node.parentNode) node.parentNode.replaceChild(frag, node);
        }
      }

      if (mdContainer) {
        var allTbls = mdContainer.querySelectorAll('table');
        for (var ti0 = 0; ti0 < allTbls.length; ti0++) {
          if (allTbls[ti0] !== tbl) upgradeUnknownMarkersInRoot(allTbls[ti0]);
        }
        var allBqs = mdContainer.querySelectorAll('blockquote');
        for (var bi0 = 0; bi0 < allBqs.length; bi0++) {
          upgradeUnknownMarkersInRoot(allBqs[bi0]);
        }
      }

      // Build collapsible Unified Diff dropdown right under Semakan Perkataan
      var origJawiText = '';
      var origRumiTokens = []; // snapshot of Rumi text with slot markers
      if (mdContainer) {
        var jLinesArr = [];
        var rLinesArr = [];
        var allTbls0 = mdContainer.querySelectorAll('table');
        for (var t0 = 0; t0 < allTbls0.length; t0++) {
          if (allTbls0[t0] === tbl) continue;
          var trs0 = allTbls0[t0].querySelectorAll('tbody tr');
          for (var r0 = 0; r0 < trs0.length; r0++) {
            var c0 = trs0[r0].querySelectorAll('td');
            if (c0.length >= 2) {
              jLinesArr.push((c0[0].textContent || '').trim());
              rLinesArr.push(c0[1].innerHTML);
            }
          }
        }
        origJawiText = jLinesArr.join('\n');
        origRumiTokens = rLinesArr;
      }

      var appliedEdits = {}; // rowIdx -> { rawOcr, newJawi, oldGuess, newRumi }

      // Wrap the Semakan Perkataan table (and its h3 heading) into a collapsible "Daftar Perkataan Baharu" dropdown
      var regDetails = document.createElement('details');
      regDetails.className = 'arkib-udiff-dropdown';
      regDetails.innerHTML =
        '<summary class="arkib-udiff-summary">' +
          '<span class="arkib-udiff-left">' +
            '<svg class="arkib-udiff-chev" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="9 18 15 12 9 6"></polyline></svg>' +
            '<span>Daftar Perkataan Baharu</span>' +
          '</span>' +
          '<span class="arkib-udiff-count">' + rows.length + ' perkataan</span>' +
        '</summary>' +
        '<div class="arkib-udiff-body" data-reg-body="1"></div>';

      // Hide the old standalone <h3>Semakan Perkataan...</h3> heading above the table (even if table is inside a wrapper div)
      var anchorEl = (tbl.parentElement && tbl.parentElement.children.length === 1 && tbl.parentElement !== mdContainer)
        ? tbl.parentElement
        : tbl;
      var prevHeading = anchorEl.previousElementSibling;
      if (prevHeading && /^H[1-6]$/.test(prevHeading.tagName) && /Semakan Perkataan/i.test(prevHeading.textContent || '')) {
        prevHeading.style.display = 'none';
      }
      if (anchorEl.parentNode) {
        anchorEl.parentNode.insertBefore(regDetails, anchorEl);
        var regBody = regDetails.querySelector('[data-reg-body="1"]');
        if (regBody) regBody.appendChild(anchorEl);
      }

      var udiffDetails = document.createElement('details');
      udiffDetails.className = 'arkib-udiff-dropdown';
      udiffDetails.innerHTML =
        '<summary class="arkib-udiff-summary">' +
          '<span class="arkib-udiff-left">' +
            '<svg class="arkib-udiff-chev" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="9 18 15 12 9 6"></polyline></svg>' +
            '<span>Semakan Perkataan (Perlu Pengesahan Manusia)</span>' +
          '</span>' +
          '<span class="arkib-udiff-count" data-udiff-count="1">0 perubahan</span>' +
        '</summary>' +
        '<div class="arkib-udiff-body">' +
          '<div class="arkib-udiff-card">' +
            '<div class="arkib-udiff-card-title">Jawi</div>' +
            '<div class="arkib-udiff-jawi" dir="rtl" contenteditable="true" spellcheck="false" data-jawi-review-input="1" data-udiff-jawi="1"></div>' +
          '</div>' +
          '<div class="arkib-udiff-card">' +
            '<div class="arkib-udiff-card-title">Rumi</div>' +
            '<div class="arkib-udiff-rumi" contenteditable="true" spellcheck="false" data-udiff-rumi="1"></div>' +
          '</div>' +
          '<div style="display:flex;justify-content:flex-end;gap:8px;margin-top:2px">' +
            '<button type="button" data-udiff-save="1" style="padding:5px 12px;border-radius:7px;border:1px solid rgba(59,130,246,0.45);background:#2563eb;color:#ffffff;font-size:12px;font-weight:600;cursor:pointer;">Simpan Suntingan</button>' +
          '</div>' +
        '</div>';

      function escUdiff(s) {
        return String(s || '')
          .replace(/&/g, '&amp;')
          .replace(/</g, '&lt;')
          .replace(/>/g, '&gt;');
      }

      function refreshUnifiedDiff() {
        var countEl = udiffDetails.querySelector('[data-udiff-count="1"]');
        var jawiBox = udiffDetails.querySelector('[data-udiff-jawi="1"]');
        var rumiBox = udiffDetails.querySelector('[data-udiff-rumi="1"]');
        var keys = Object.keys(appliedEdits);
        if (countEl) {
          countEl.textContent = keys.length + ' perubahan';
          countEl.classList.toggle('has-changes', keys.length > 0);
        }
        // 1. Render Jawi RTL Unified Diff
        if (jawiBox) {
          var jHtml = escUdiff(origJawiText).replace(/\n/g, '<br>');
          for (var ki = 0; ki < keys.length; ki++) {
            var ed = appliedEdits[keys[ki]];
            if (ed && ed.rawOcr && ed.newJawi && ed.rawOcr !== ed.newJawi) {
              var safeRaw = escUdiff(ed.rawOcr);
              var safeNew = escUdiff(ed.newJawi);
              var diffSpan =
                '<span class="arkib-review-slot">' +
                  '<span class="arkib-unk-badge is-struck">' + safeRaw + '</span>' +
                  '<span class="arkib-verified-badge">' + safeNew + '</span>' +
                '</span>';
              jHtml = jHtml.replace(safeRaw, diffSpan);
            }
          }
          jawiBox.innerHTML = jHtml || '<span style="opacity:0.6">—</span>';
        }
        // 2. Render Rumi Unified Diff directly from live table Rumi cells (already has red/strikethrough/green badges!)
        if (rumiBox && mdContainer) {
          var liveRumiLines = [];
          var tList = mdContainer.querySelectorAll('table');
          for (var ti = 0; ti < tList.length; ti++) {
            if (tList[ti] === tbl) continue;
            var mTrs = tList[ti].querySelectorAll('tbody tr');
            for (var mi = 0; mi < mTrs.length; mi++) {
              var mC = mTrs[mi].querySelectorAll('td');
              if (mC.length >= 2) liveRumiLines.push(mC[1].innerHTML);
            }
          }
          rumiBox.innerHTML = liveRumiLines.length
            ? liveRumiLines.join('<br>')
            : (origRumiTokens.join('<br>') || '<span style="opacity:0.6">—</span>');
        }
      }

      if (regDetails.parentNode) {
        if (regDetails.nextSibling) regDetails.parentNode.insertBefore(udiffDetails, regDetails.nextSibling);
        else regDetails.parentNode.appendChild(udiffDetails);
      }

      // Allow direct manual edits inside the Jawi / Rumi boxes to sync back to the main table & Bacaan Rumi
      var udiffSaveBtn = udiffDetails.querySelector('[data-udiff-save="1"]');
      if (udiffSaveBtn) {
        udiffSaveBtn.onclick = function () {
          var jBox = udiffDetails.querySelector('[data-udiff-jawi="1"]');
          var rBox = udiffDetails.querySelector('[data-udiff-rumi="1"]');
          var jLinesEdited = jBox ? (jBox.innerText || '').split(/\r?\n/).map(function (s) { return s.trim(); }).filter(Boolean) : [];
          var rLinesEdited = rBox ? (rBox.innerText || '').split(/\r?\n/).map(function (s) { return s.trim(); }).filter(Boolean) : [];
          if (mdContainer) {
            var tList2 = mdContainer.querySelectorAll('table');
            for (var t2 = 0; t2 < tList2.length; t2++) {
              if (tList2[t2] === tbl) continue;
              var trs2 = tList2[t2].querySelectorAll('tbody tr');
              for (var r2 = 0; r2 < trs2.length; r2++) {
                var tds2 = trs2[r2].querySelectorAll('td');
                if (tds2.length >= 2) {
                  if (jLinesEdited[r2]) tds2[0].textContent = jLinesEdited[r2];
                  if (rLinesEdited[r2]) tds2[1].textContent = rLinesEdited[r2];
                }
              }
            }
            if (rLinesEdited.length) {
              var bqs2 = mdContainer.querySelectorAll('blockquote');
              if (bqs2.length) {
                var targetBq = bqs2[bqs2.length - 1];
                targetBq.innerHTML = rLinesEdited.map(function (ln) { return '<p>' + escUdiff(ln) + '</p>'; }).join('');
              }
            }
          }
          udiffSaveBtn.textContent = '✓ Disimpan';
          udiffSaveBtn.style.background = '#16a34a';
          setTimeout(function () {
            udiffSaveBtn.textContent = 'Simpan Suntingan';
            udiffSaveBtn.style.background = '#2563eb';
          }, 1800);
        };
      }
      refreshUnifiedDiff();

      var JAWI_VERIFIED_STORAGE_KEY = 'arkib_jawi_verified_v1';
      function loadSavedJawiVerifications() {
        try {
          var raw = localStorage.getItem(JAWI_VERIFIED_STORAGE_KEY);
          var obj = raw ? JSON.parse(raw) : {};
          return obj && typeof obj === 'object' ? obj : {};
        } catch (_) { return {}; }
      }
      function saveJawiVerificationLocal(key, val) {
        try {
          var map = loadSavedJawiVerifications();
          if (val) map[key] = val;
          else delete map[key];
          localStorage.setItem(JAWI_VERIFIED_STORAGE_KEY, JSON.stringify(map));
        } catch (_) {}
      }
      var sharedFeedback = (window.__arkibShared && window.__arkibShared.serverJawiFeedback) || {};
      var savedVerifMap = Object.assign({}, loadSavedJawiVerifications(), sharedFeedback);
      var rowHydrators = [];
      if (!(window.__arkibShared && window.__arkibShared.serverJawiHydrated)) {
        hydrateJawiFeedbackFromServer(function (serverMap) {
          for (var hi = 0; hi < rowHydrators.length; hi++) {
            rowHydrators[hi](serverMap);
          }
        });
      }

      for (var r = 0; r < rows.length; r++) {
        (function (row, rowIdx) {
          var tds = row.querySelectorAll('td');
          if (tds.length < 3) return;
          var rawOcr = (tds[0].textContent || '').trim();
          var initJawi = (tds[1].textContent || '').trim();
          var initRumi = (tds[2].textContent || '').trim();
          if (initJawi === '—' || initJawi === '-') initJawi = '';
          if (initRumi === '—' || initRumi === '-') initRumi = '';

          var inpStyle =
            'width:100%;min-width:120px;padding:6px 10px;border-radius:7px;' +
            'border:1px solid rgba(148,163,184,0.28);background:rgba(128,128,128,0.08);' +
            'color:inherit;font-size:13px;outline:none;transition:border-color 0.15s ease;';

          var jawiInp = document.createElement('input');
          jawiInp.type = 'text';
          jawiInp.dir = 'rtl';
          jawiInp.setAttribute('data-jawi-review-input', '1');
          jawiInp.value = initJawi;
          jawiInp.placeholder = 'Taip Jawi...';
          jawiInp.style.cssText = inpStyle + 'font-family:inherit;text-align:right;';
          jawiInp.onfocus = function () { jawiInp.style.borderColor = '#3b82f6'; };
          jawiInp.onblur = function () { jawiInp.style.borderColor = 'rgba(148,163,184,0.28)'; };

          var rumiInp = document.createElement('input');
          rumiInp.type = 'text';
          rumiInp.value = initRumi;
          rumiInp.placeholder = 'Taip Rumi...';
          rumiInp.style.cssText = inpStyle;
          rumiInp.onfocus = function () { rumiInp.style.borderColor = '#3b82f6'; };
          rumiInp.onblur = function () { rumiInp.style.borderColor = 'rgba(148,163,184,0.28)'; };

          tds[1].innerHTML = '';
          tds[1].appendChild(jawiInp);
          tds[2].innerHTML = '';
          tds[2].appendChild(rumiInp);

          var tdAct = document.createElement('td');
          tdAct.style.cssText = 'text-align:right;white-space:nowrap;';
          var applyBtn = document.createElement('button');
          applyBtn.type = 'button';
          applyBtn.textContent = 'Guna';
          applyBtn.style.cssText =
            'padding:5px 12px;border-radius:7px;border:1px solid rgba(59,130,246,0.45);' +
            'background:#2563eb;color:#ffffff;font-size:12px;font-weight:600;cursor:pointer;' +
            'transition:opacity 0.15s ease,background 0.15s ease;';

          var undoBtn = document.createElement('button');
          undoBtn.type = 'button';
          undoBtn.textContent = 'Batal';
          undoBtn.title = 'Batalkan perubahan dan padam daripada memori';
          undoBtn.style.cssText =
            'display:none;margin-left:6px;padding:5px 10px;border-radius:7px;' +
            'border:1px solid rgba(148,163,184,0.32);background:transparent;' +
            'color:inherit;font-size:12px;font-weight:500;cursor:pointer;';

          var appliedPrevJawi = rawOcr;

          function updateJawiCell(fromJawi, toJawi) {
            if (!mdContainer || !fromJawi || !toJawi) return;
            var allTables = mdContainer.querySelectorAll('table');
            for (var ti = 0; ti < allTables.length; ti++) {
              var mainTbl = allTables[ti];
              if (mainTbl === tbl) continue;
              var mRows = mainTbl.querySelectorAll('tbody tr');
              for (var mi = 0; mi < mRows.length; mi++) {
                var jCell = mRows[mi].querySelector('td');
                if (jCell && jCell.textContent && jCell.textContent.indexOf(fromJawi) !== -1) {
                  jCell.textContent = jCell.textContent.replace(fromJawi, toJawi);
                }
              }
            }
          }

          function setSlotVerified(verifiedText, verifStatus) {
            if (!mdContainer) return;
            var slots = mdContainer.querySelectorAll('[data-arkib-unk-slot="' + rowIdx + '"]');
            var isStaged = verifStatus === 'staged';
            for (var si = 0; si < slots.length; si++) {
              var slot = slots[si];
              var red = slot.querySelector(DOM_SELECTORS.unkBadge);
              var existingGreen = slot.querySelector(DOM_SELECTORS.verifiedBadge);
              if (verifiedText) {
                if (red) red.classList.add('is-struck');
                if (!existingGreen) {
                  existingGreen = document.createElement('span');
                  existingGreen.className = 'arkib-verified-badge';
                  slot.appendChild(existingGreen);
                }
                existingGreen.textContent = verifiedText;
                if (isStaged) {
                  existingGreen.setAttribute('data-arkib-status', 'staged');
                  existingGreen.style.background = 'rgba(245,158,11,0.18)';
                  existingGreen.style.borderColor = 'rgba(245,158,11,0.55)';
                  existingGreen.style.color = '#fbbf24';
                  existingGreen.title = 'Menunggu pengesahan kedua / pentadbir (staged)';
                } else {
                  existingGreen.setAttribute('data-arkib-status', 'verified');
                  existingGreen.style.background = '';
                  existingGreen.style.borderColor = '';
                  existingGreen.style.color = '';
                  existingGreen.title = 'Disahkan (verified)';
                }
              } else {
                if (red) red.classList.remove('is-struck');
                if (existingGreen) existingGreen.remove();
              }
            }
          }

          function applyChange(skipNetwork, forcedStatus) {
            var newJawi = (jawiInp.value || '').trim();
            var newRumi = (rumiInp.value || '').trim();
            if (!newJawi && !newRumi) {
              rumiInp.focus();
              return;
            }
            var curStatus = forcedStatus || 'staged';
            if (newJawi) {
              updateJawiCell(appliedPrevJawi, newJawi);
              appliedPrevJawi = newJawi;
            }
            if (newRumi) {
              setSlotVerified(newRumi, curStatus);
            }
            appliedEdits[String(rowIdx)] = {
              rawOcr: rawOcr,
              newJawi: newJawi || rawOcr,
              oldGuess: initRumi || rawOcr,
              newRumi: newRumi
            };
            refreshUnifiedDiff();
            saveJawiVerificationLocal(rawOcr, { jawi: newJawi, rumi: newRumi, status: curStatus });

            if (curStatus === 'verified') {
              applyBtn.textContent = '✓ Disahkan';
              applyBtn.style.background = '#16a34a';
              applyBtn.style.borderColor = 'rgba(22,163,74,0.5)';
            } else {
              applyBtn.textContent = skipNetwork ? '⏳ Staged' : '✓ Disimpan';
              applyBtn.style.background = '#d97706';
              applyBtn.style.borderColor = 'rgba(245,158,11,0.55)';
            }
            undoBtn.style.display = 'inline-block';

            if (skipNetwork) return;
            // Persist human confirmation to ArkibVision's SQLite WAL HITL store
            try {
              var fbUrl = API_BASE + '/v1/jawi-feedback';
              fetch(fbUrl, {
                method: 'POST',
                headers: arkibAuthHeaders({ 'Content-Type': 'application/json' }),
                body: JSON.stringify({
                  raw_ocr: rawOcr,
                  corrected_jawi: newJawi,
                  corrected_rumi: newRumi
                })
              }).then(function (resp) {
                return resp && resp.ok ? resp.json() : null;
              }).then(function (data) {
                if (!data) return;
                var st = data.verification_status || 'staged';
                var conf = data.confirmations || 1;
                var fbStore = (window.__arkibShared && window.__arkibShared.serverJawiFeedback) || {};
                fbStore[rawOcr] = { jawi: newJawi, rumi: newRumi, status: st, confirmations: conf };
                if (window.__arkibShared) window.__arkibShared.serverJawiFeedback = fbStore;
                saveJawiVerificationLocal(rawOcr, fbStore[rawOcr]);
                if (newRumi) setSlotVerified(newRumi, st);
                if (st === 'verified') {
                  applyBtn.textContent = '✓ Disahkan';
                  applyBtn.style.background = '#16a34a';
                  applyBtn.style.borderColor = 'rgba(22,163,74,0.5)';
                  applyBtn.title = 'Disahkan (' + conf + ' pengesahan) — aktif untuk semua sembang akan datang';
                } else {
                  applyBtn.textContent = '⏳ Staged (' + conf + '/2)';
                  applyBtn.style.background = '#d97706';
                  applyBtn.style.borderColor = 'rgba(245,158,11,0.55)';
                  applyBtn.title = 'Disimpan sebagai staged — perlukan 1 lagi pengesahan atau kelulusan pentadbir';
                }
              }).catch(function () {});
            } catch (_) {}
          }

          function undoChange() {
            updateJawiCell(appliedPrevJawi, rawOcr);
            appliedPrevJawi = rawOcr;
            setSlotVerified('', null);
            delete appliedEdits[String(rowIdx)];
            if (window.__arkibShared && window.__arkibShared.serverJawiFeedback) {
              delete window.__arkibShared.serverJawiFeedback[rawOcr];
            }
            refreshUnifiedDiff();
            saveJawiVerificationLocal(rawOcr, null);
            applyBtn.textContent = 'Guna';
            applyBtn.style.background = '#2563eb';
            applyBtn.style.borderColor = 'rgba(59,130,246,0.45)';
            applyBtn.title = '';
            undoBtn.style.display = 'none';
            try {
              var fbUrl = API_BASE + '/v1/jawi-feedback';
              fetch(fbUrl, {
                method: 'DELETE',
                headers: arkibAuthHeaders({ 'Content-Type': 'application/json' }),
                body: JSON.stringify({ raw_ocr: rawOcr })
              }).catch(function () {});
            } catch (_) {}
          }

          applyBtn.onclick = function () { applyChange(false); };
          undoBtn.onclick = undoChange;
          jawiInp.onkeydown = function (e) { if (e.key === 'Enter') { e.preventDefault(); applyChange(false); } };
          rumiInp.onkeydown = function (e) { if (e.key === 'Enter') { e.preventDefault(); applyChange(false); } };

          tdAct.appendChild(applyBtn);
          tdAct.appendChild(undoBtn);
          row.appendChild(tdAct);

          function hydrateRowFromMap(srcMap) {
            if (!srcMap || !srcMap[rawOcr]) return;
            var rec = srcMap[rawOcr];
            if (rec.jawi) jawiInp.value = rec.jawi;
            if (rec.rumi) rumiInp.value = rec.rumi;
            applyChange(true, rec.status || 'verified');
          }
          rowHydrators.push(hydrateRowFromMap);
          hydrateRowFromMap(savedVerifMap);
        })(rows[r], r);
      }
    }
  }

  // ─── Guest Consent Result Persistence (survives chat switches & reloads) ───
  var CONSENT_CACHE_KEY = 'arkib_guest_consent_cache_v1';
  var CONSENT_CACHE_MAX = 50;
  var CONSENT_CACHE_TTL_MS = 7 * 24 * 60 * 60 * 1000;

  function loadConsentCacheStore() {
    try {
      var raw = localStorage.getItem(CONSENT_CACHE_KEY);
      var parsed = raw ? JSON.parse(raw) : {};
      if (!parsed || typeof parsed !== 'object') return {};
      var now = Date.now();
      var dirty = false;
      Object.keys(parsed).forEach(function (k) {
        var entry = parsed[k];
        if (!entry || !entry.savedAt || (now - entry.savedAt) > CONSENT_CACHE_TTL_MS) {
          delete parsed[k];
          dirty = true;
        }
      });
      if (dirty) {
        try { localStorage.setItem(CONSENT_CACHE_KEY, JSON.stringify(parsed)); } catch (_) {}
      }
      return parsed;
    } catch (_) {
      return {};
    }
  }

  function getConsentBannerKeys(wrapEl, msgWrap) {
    var convPath = String(window.location.pathname || '/').replace(/\/+$/, '') || '/';
    var allWraps = Array.prototype.slice.call(document.querySelectorAll('.arkib-guest-consent-wrap'));
    var bannerIdx = allWraps.indexOf(wrapEl);
    if (bannerIdx < 0) bannerIdx = allWraps.length;
    var imgs = Array.prototype.slice.call(document.querySelectorAll('main img[src]')).filter(function (im) {
      var s = im.getAttribute('src') || '';
      return s && !/favicon|avatar|icon|logo|\/public\/profile-photo\/|\/staff\/profile-photo\//i.test(s);
    });
    var imgKey = 'noimg';
    if (imgs.length) {
      var s = String(imgs[imgs.length - 1].getAttribute('src') || '');
      if (s.indexOf('data:image/') === 0) {
        imgKey = 'data_' + s.length + '_' + s.slice(20, 48);
      } else {
        imgKey = s.split('?')[0].slice(-64);
      }
    }
    var msgId = (msgWrap && (msgWrap.getAttribute('data-message-id') || msgWrap.id)) || ('b' + bannerIdx);
    return {
      primary: convPath + '::' + msgId + '::' + imgKey,
      fallback: convPath + '::' + bannerIdx
    };
  }

  function saveConsentCacheEntry(wrapEl, msgWrap, entry) {
    try {
      var keys = getConsentBannerKeys(wrapEl, msgWrap);
      var store = loadConsentCacheStore();
      var payload = Object.assign({}, entry, { savedAt: Date.now() });
      store[keys.primary] = payload;
      store[keys.fallback] = payload;
      var allKeys = Object.keys(store);
      if (allKeys.length > CONSENT_CACHE_MAX) {
        allKeys.sort(function (a, b) {
          return (store[a].savedAt || 0) - (store[b].savedAt || 0);
        });
        while (allKeys.length > CONSENT_CACHE_MAX) {
          delete store[allKeys.shift()];
        }
      }
      localStorage.setItem(CONSENT_CACHE_KEY, JSON.stringify(store));
    } catch (_) {}
  }

  function applyMutedConsentBtnStyle(btn, muted) {
    if (muted) {
      btn.style.opacity = '0.82';
      btn.style.background = 'rgba(148, 163, 184, 0.16)';
      btn.style.border = '1px solid rgba(148, 163, 184, 0.35)';
      btn.style.color = 'inherit';
    } else {
      btn.style.opacity = '';
      btn.style.background = '';
      btn.style.border = '';
      btn.style.color = '';
    }
  }

  function hydrateGuestConsentFromCache(wrapEl, btnEl, resEl, msgWrap, isEnConsent) {
    if (!wrapEl || !btnEl || !resEl) return false;
    var keys = getConsentBannerKeys(wrapEl, msgWrap);
    var store = loadConsentCacheStore();
    var entry = store[keys.primary] || store[keys.fallback];
    if (!entry || !entry.html) return false;

    resEl.style.display = 'block';
    resEl.style.borderColor = (entry.resultType === 'zero_face' || entry.resultType === 'fallback')
      ? 'rgba(245, 158, 11, 0.45)'
      : 'rgba(16, 163, 127, 0.35)';
    resEl.style.color = '';
    resEl.style.whiteSpace = 'normal';
    resEl.innerHTML = entry.html;
    if (entry.resultType === 'zero_face' && Array.isArray(entry.actionLabels) && entry.actionLabels.length && !resEl.querySelector('.arkib-zerof-actions')) {
      var zfHydrated = buildZeroFaceActionChips(entry.isEn !== false ? isEnConsent : false, entry.actionLabels);
      var zfHydKey = computeArkibInlineCardKey(msgWrap, resEl, 'zf');
      zfHydrated.setAttribute('data-arkib-card-key', zfHydKey);
      resEl.appendChild(zfHydrated);
      rehydrateArkibInlineResultsStack(zfHydrated, getArkibConvIdFromLocation(), zfHydKey, 'arkib-zerof-action-result');
    }
    btnEl.disabled = !!entry.btnDisabled;
    btnEl.textContent = entry.btnLabel || (isEnConsent ? 'Check Again' : 'Semak Semula');
    applyMutedConsentBtnStyle(btnEl, !!entry.btnMuted);
    return true;
  }

  // ─── Zero-Face Non-Human Image Quick Actions (shared by inline consent box & chat replies) ───
  function mapZeroFaceLabelToPrompt(label, isEn) {
    var low = String(label || '').toLowerCase();
    if (/history|sejarah|context|konteks/.test(low)) {
      return isEn
        ? 'Relate this image to Malaysian history or cultural context, noting any verifiable historical significance.'
        : 'Kaitkan gambar ini dengan sejarah atau konteks budaya Malaysia serta nyatakan nilai sejarah yang boleh disahkan.';
    }
    if (/ocr|jawi|text|teks/.test(low)) {
      return isEn
        ? 'Extract all visible text from this image.'
        : 'Ekstrak semua teks yang kelihatan dalam gambar ini.';
    }
    if (/restore|enhance|pulih|tingkatkan/.test(low)) {
      return isEn
        ? 'Restore and enhance this image to improve clarity and resolution.'
        : 'Pulihkan dan tingkatkan kejelasan serta resolusi gambar ini.';
    }
    if (/tag|caption|kapsyen/.test(low)) {
      return isEn
        ? 'Generate concise archival tags and a formal archival caption for this image.'
        : 'Jana tag arkib ringkas dan kapsyen arkib rasmi bagi gambar ini.';
    }
    if (/detail|setting|perincian|latar/.test(low)) {
      return isEn
        ? 'Describe the visual details, architecture, and setting of this photograph.'
        : 'Huraikan perincian visual, seni bina, dan latar foto ini.';
    }
    return isEn
      ? (label + ' for this image.')
      : (label + ' bagi gambar ini.');
  }

  // ─── Stacked Inline Action Results & Persistent localStorage Cache (LRU <= 25 convs) ───
  var INLINE_RESULTS_PREFIX = 'arkib_inline_results_v1:';
  var INLINE_RESULTS_MAX_CONVS = 25;

  function getArkibConvIdFromLocation() {
    try {
      var p = String(window.location.pathname || '').replace(/\/+$/, '');
      var m = p.match(/^\/c\/(?!new$)([a-zA-Z0-9_-]+)/);
      return m ? m[1] : '';
    } catch (_) {
      return '';
    }
  }

  function hashArkibShortString(str) {
    var h = 2166136261;
    var s = String(str || '');
    for (var i = 0; i < s.length; i++) {
      h ^= s.charCodeAt(i);
      h = Math.imul(h, 16777619);
    }
    return (h >>> 0).toString(36);
  }

  function computeArkibInlineCardKey(msgWrap, box, kind) {
    var prefix = kind || 'q';
    try {
      if (msgWrap && msgWrap.getAttribute) {
        var mid = msgWrap.getAttribute('data-message-id') || '';
        if (mid && !/^:r[0-9a-z]+:$/i.test(mid)) {
          return prefix + '_mid_' + mid.replace(/[^a-zA-Z0-9_-]/g, '').slice(0, 48);
        }
      }
      var allTurns = Array.prototype.slice.call(document.querySelectorAll('main .agent-turn, main [data-testid*="message"]'));
      var tIdx = msgWrap ? allTurns.indexOf(msgWrap) : -1;
      var rawText = '';
      var srcEl = box || msgWrap;
      if (srcEl) {
        var clone = srcEl.cloneNode(true);
        if (clone.querySelectorAll) {
          clone.querySelectorAll('.sh-q-root, .arkib-q-results-stack, .arkib-zerof-actions, .arkib-guest-consent-wrap').forEach(function (n) {
            try { n.remove(); } catch (_) {}
          });
        }
        rawText = String(clone.textContent || '')
          .replace(/<!--\s*ARKIB_(?:UI|CONSENT):[\s\S]*?-->/gi, '')
          .replace(/\s+/g, ' ')
          .trim()
          .slice(0, 180);
      }
      return prefix + '_t' + (tIdx >= 0 ? tIdx : 'x') + '_' + hashArkibShortString(rawText);
    } catch (_) {
      return prefix + '_fallback';
    }
  }

  function normalizeArkibActionKey(choiceOrLabel) {
    if (choiceOrLabel && typeof choiceOrLabel === 'object') {
      if (choiceOrLabel.actionId) {
        return String(choiceOrLabel.actionId).trim().toLowerCase().replace(/[^a-z0-9_-]+/g, '_');
      }
      var combined = String((choiceOrLabel.label || '') + ' ' + (choiceOrLabel.prompt || '')).toLowerCase();
      if (/authenticity|ketulenan|ai\s*signs|tanda\s*ai|tampering/.test(combined)) return 'check_auth';
      if (/assess.*quality|nilai\s*kualiti|resolution.*lighting|resolusi.*pencahayaan|damage.*conservation|kerosakan\s*dokumen/.test(combined)) return 'assess_quality';
      if (/face_restore|restore\s*face|pulihara\s*wajah/.test(combined)) return 'restore_face';
      if (/identify.*face|kenal\s*pasti\s*wajah/.test(combined)) return 'identify_face';
      if (/super-resolution|4[x×]|tajamkan\s*lagi/.test(combined)) return 'super_res_4x';
      if (/restore|enhance|pulihara|pulihkan/.test(combined)) return 'restore_photo';
      if (/signboard|papan\s*tanda/.test(combined)) return 'read_signboard';
      if (/transcribe|ocr|jawi|baca\s*&?\s*transkripsi/.test(combined)) return 'ocr_text';
      if (/translate|terjemah|dbp/.test(combined)) return 'translate_dbp';
      if (/describe|terangkan/.test(combined)) return 'describe_image';
      var base = String(choiceOrLabel.label || choiceOrLabel.key || 'action');
      return base.toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_+|_+$/g, '').slice(0, 48) || 'action';
    }
    var lblLow = String(choiceOrLabel || '').toLowerCase();
    if (/authenticity|ketulenan|ai\s*signs|tanda\s*ai/.test(lblLow)) return 'check_auth';
    if (/assess.*quality|nilai\s*kualiti/.test(lblLow)) return 'assess_quality';
    if (/restore|enhance|pulih|tingkatkan/.test(lblLow)) return 'restore_photo';
    if (/ocr|jawi|text|teks/.test(lblLow)) return 'ocr_text';
    if (/history|sejarah|context|konteks/.test(lblLow)) return 'history_context';
    if (/tag|caption|kapsyen/.test(lblLow)) return 'archival_tags';
    if (/detail|setting|perincian|latar/.test(lblLow)) return 'visual_details';
    return lblLow.replace(/[^a-z0-9]+/g, '_').replace(/^_+|_+$/g, '').slice(0, 48) || 'action';
  }

  function sanitizeArkibMarkdownForCache(rawMarkdown, aggressiveStripDataUri) {
    var md = String(rawMarkdown || '');
    var maxDataLen = aggressiveStripDataUri ? 1 : 120000;
    return md.replace(/!\[([^\]]*)\]\((data:image\/[^)\s]+)\)/gi, function (full, alt, uri) {
      if (uri.length >= maxDataLen) {
        return alt ? ('*[' + alt + ' — inline image omitted from local cache]*') : '';
      }
      return full;
    });
  }

  function evictOldArkibInlineResultConvs(keepConvId, maxConvs) {
    try {
      var limit = typeof maxConvs === 'number' ? maxConvs : INLINE_RESULTS_MAX_CONVS;
      var byConv = {};
      for (var i = 0; i < localStorage.length; i++) {
        var k = localStorage.key(i);
        if (!k || k.indexOf(INLINE_RESULTS_PREFIX) !== 0) continue;
        var rest = k.slice(INLINE_RESULTS_PREFIX.length);
        var sep = rest.indexOf(':');
        if (sep <= 0) continue;
        var cid = rest.slice(0, sep);
        var ts = 0;
        try {
          var parsed = JSON.parse(localStorage.getItem(k) || 'null');
          if (parsed && typeof parsed.updatedAt === 'number') ts = parsed.updatedAt;
        } catch (_) {}
        if (!byConv[cid]) byConv[cid] = { cid: cid, keys: [], updatedAt: ts };
        byConv[cid].keys.push(k);
        if (ts > byConv[cid].updatedAt) byConv[cid].updatedAt = ts;
      }
      var convList = Object.keys(byConv).map(function (cid) { return byConv[cid]; });
      if (convList.length <= limit) return;
      convList.sort(function (a, b) { return a.updatedAt - b.updatedAt; });
      var excess = convList.length - limit;
      for (var j = 0; j < convList.length && excess > 0; j++) {
        if (keepConvId && convList[j].cid === keepConvId) continue;
        convList[j].keys.forEach(function (rk) {
          try { localStorage.removeItem(rk); } catch (_) {}
        });
        excess--;
      }
    } catch (_) {}
  }

  function loadArkibInlineResultsEntry(convId, cardKey) {
    if (!convId || !cardKey) return null;
    try {
      var raw = localStorage.getItem(INLINE_RESULTS_PREFIX + convId + ':' + cardKey);
      if (!raw) return null;
      var parsed = JSON.parse(raw);
      if (!parsed || typeof parsed !== 'object' || !parsed.actions || typeof parsed.actions !== 'object') return null;
      return parsed;
    } catch (_) {
      return null;
    }
  }

  function saveArkibInlineActionResult(convId, cardKey, item) {
    if (!convId || !cardKey || !item || !item.actionKey) return false;
    var storageKey = INLINE_RESULTS_PREFIX + convId + ':' + cardKey;
    var existing = loadArkibInlineResultsEntry(convId, cardKey) || {
      convId: convId,
      cardKey: cardKey,
      updatedAt: Date.now(),
      order: [],
      actions: {}
    };
    if (!Array.isArray(existing.order)) existing.order = [];
    if (existing.order.indexOf(item.actionKey) === -1) {
      existing.order.push(item.actionKey);
    }
    var nowTs = Date.now();
    existing.updatedAt = nowTs;
    existing.actions[item.actionKey] = {
      actionKey: item.actionKey,
      title: String(item.title || item.actionKey),
      elapsedSec: Number(item.elapsedSec) || 1,
      rawMarkdown: sanitizeArkibMarkdownForCache(item.rawMarkdown, false),
      lang: item.lang === 'bm' ? 'bm' : 'en',
      savedAt: nowTs
    };
    try {
      evictOldArkibInlineResultConvs(convId, INLINE_RESULTS_MAX_CONVS);
      localStorage.setItem(storageKey, JSON.stringify(existing));
      return true;
    } catch (_quotaErr) {
      try {
        evictOldArkibInlineResultConvs(convId, Math.max(5, Math.floor(INLINE_RESULTS_MAX_CONVS / 2)));
        Object.keys(existing.actions).forEach(function (ak) {
          existing.actions[ak].rawMarkdown = sanitizeArkibMarkdownForCache(existing.actions[ak].rawMarkdown, true);
        });
        localStorage.setItem(storageKey, JSON.stringify(existing));
        return true;
      } catch (_) {
        return false;
      }
    }
  }

  function ensureArkibResultsStack(container) {
    if (!container) return null;
    var stack = container.querySelector('.arkib-q-results-stack');
    if (!stack) {
      stack = document.createElement('div');
      stack.className = 'arkib-q-results-stack';
      stack.setAttribute('data-arkib-compare-rendered', '1');
      stack.style.cssText = 'margin-top:10px;display:flex;flex-direction:column;gap:8px;';
      container.appendChild(stack);
    }
    return stack;
  }

  function getOrCreateArkibActionPanel(container, actionKey, panelClassName) {
    var stack = ensureArkibResultsStack(container);
    if (!stack) return null;
    var cls = panelClassName || 'arkib-q-action-result';
    var existing = null;
    var children = stack.children || [];
    for (var i = 0; i < children.length; i++) {
      if (children[i].getAttribute && children[i].getAttribute('data-arkib-action-id') === actionKey) {
        existing = children[i];
        break;
      }
    }
    if (existing) return existing;
    var panel = document.createElement('div');
    panel.className = cls;
    panel.setAttribute('data-arkib-action-id', actionKey);
    panel.setAttribute('data-arkib-compare-rendered', '1');
    panel.style.cssText = 'padding:10px 12px;border-radius:8px;border:1px solid rgba(148,163,184,0.35);font-size:13px;line-height:1.55;white-space:normal;';
    stack.appendChild(panel);
    return panel;
  }

  function renderArkibCompletedActionPanel(panel, title, elapsedSec, rawMarkdown) {
    if (!panel) return;
    var esc = function (s) {
      return String(s || '')
        .replace(/&/g, '&amp;')
        .replace(/</g, '&lt;')
        .replace(/>/g, '&gt;')
        .replace(/"/g, '&quot;')
        .replace(/'/g, '&#39;');
    };
    panel.style.display = 'block';
    panel.style.borderColor = 'rgba(16, 163, 127, 0.4)';
    panel.style.background = 'rgba(16, 163, 127, 0.05)';
    panel.style.color = '';
    panel.setAttribute('data-arkib-compare-rendered', '1');
    panel.innerHTML =
      '<div style="display:flex;align-items:center;justify-content:space-between;gap:8px;margin-bottom:6px;padding-bottom:6px;border-bottom:1px solid rgba(128,128,128,0.2);">' +
        '<span style="font-weight:600;font-size:13px;">' + esc(title) + '</span>' +
        '<span style="font-size:11px;opacity:0.7;">' + esc((Number(elapsedSec) || 1) + 's') + '</span>' +
      '</div>' +
      '<div>' + renderArkibInlineMarkdown(rawMarkdown) + '</div>';
  }

  function rehydrateArkibInlineResultsStack(container, convId, cardKey, panelClassName) {
    if (!container || !convId || !cardKey) return 0;
    var entry = loadArkibInlineResultsEntry(convId, cardKey);
    if (!entry || !entry.actions) return 0;
    var keys = Array.isArray(entry.order) && entry.order.length
      ? entry.order.slice()
      : Object.keys(entry.actions).sort(function (a, b) {
          return ((entry.actions[a] && entry.actions[a].savedAt) || 0) - ((entry.actions[b] && entry.actions[b].savedAt) || 0);
        });
    var count = 0;
    keys.forEach(function (ak) {
      var rec = entry.actions[ak];
      if (!rec || !rec.rawMarkdown) return;
      var panel = getOrCreateArkibActionPanel(container, rec.actionKey || ak, panelClassName);
      if (panel) {
        renderArkibCompletedActionPanel(panel, rec.title || ak, rec.elapsedSec || 1, rec.rawMarkdown);
        count++;
      }
    });
    return count;
  }

  function ensureArkibConsentPulseStyle() {
    if (!document.getElementById('arkib-consent-pulse-style')) {
      var pStyle = document.createElement('style');
      pStyle.id = 'arkib-consent-pulse-style';
      pStyle.textContent = '@keyframes arkibConsentPulse{0%,100%{opacity:1;transform:scale(1)}50%{opacity:0.35;transform:scale(0.82)}}';
      document.head.appendChild(pStyle);
    }
  }

  async function extractLastUploadedImageDataUri(signal) {
    var allImgs = Array.prototype.slice.call(document.querySelectorAll('main img[src]')).filter(function (im) {
      var s = im.getAttribute('src') || '';
      if (!s || /favicon|avatar|icon|logo|\/public\/profile-photo\/|\/staff\/profile-photo\//i.test(s)) return false;
      if (im.closest && im.closest('.arkib-q-results-stack, .arkib-q-action-result, .arkib-zerof-action-result, .arkib-guest-consent-result, [data-a2ui-ba-grid="1"], [data-a2ui-signboard-card="1"]')) return false;
      return true;
    });
    var uploadedImgs = allImgs.filter(function (im) {
      var s = im.getAttribute('src') || '';
      return !/\/(?:enhanced|restored|media\/enhanced|media\/restored)\//i.test(s);
    });
    var imgs = uploadedImgs.length ? uploadedImgs : allImgs;
    var lastImg = imgs.length ? imgs[imgs.length - 1] : null;
    if (!lastImg) return null;
    var src = lastImg.getAttribute('src') || '';
    if (src.indexOf('data:image/') === 0) {
      return src;
    }
    var fResp = await fetch(src, { credentials: 'include', signal: signal });
    if (!fResp.ok) {
      throw new Error('Could not read uploaded image (HTTP ' + fResp.status + ')');
    }
    var blob = await fResp.blob();
    return await new Promise(function (resolve, reject) {
      var fr = new FileReader();
      fr.onloadend = function () { resolve(fr.result || ''); };
      fr.onerror = function () { reject(new Error('Failed to encode uploaded image')); };
      fr.readAsDataURL(blob);
    });
  }

  function renderArkibInlineMarkdown(replyTxt) {
    var escMd = function (s) {
      return String(s || '')
        .replace(/&/g, '&amp;')
        .replace(/</g, '&lt;')
        .replace(/>/g, '&gt;')
        .replace(/"/g, '&quot;')
        .replace(/'/g, '&#39;');
    };
    var trimmedReply = String(replyTxt || '')
      .replace(/<!--\s*ARKIB_(?:UI|CONSENT):[\s\S]*?-->/gi, '')
      .replace(/\n+(?:###\s*)?(?:Next Steps|Langkah Seterusnya)[\s\S]*$/i, '')
      .replace(/\n+(?:###\s*)?(?:What would you like to do with this image\?|Apa yang anda ingin lakukan dengan gambar ini\?)[\s\S]*$/i, '')
      .trim();
    var lines = trimmedReply.split(/\r?\n/);
    var htmlBlocks = [];
    var pendingGallery = [];
    function flushGallery() {
      if (!pendingGallery.length) return;
      var beforeItem = null;
      var afterItem = null;
      if (pendingGallery.length >= 2) {
        pendingGallery.forEach(function (item) {
          var src = item.url || '';
          var alt = item.alt || '';
          if (!beforeItem && (/_before_/i.test(src) || /\b(before|sebelum|original|asal)\b/i.test(alt))) {
            beforeItem = item;
          } else if (!afterItem && (/_enhanced_/i.test(src) || /\b(after|selepas|setelah|enhanced|restored|upscaled|dipulih)\b/i.test(alt))) {
            afterItem = item;
          }
        });
      }
      if (beforeItem && afterItem && beforeItem !== afterItem) {
        var isMalay = /\b(sebelum|selepas|asal|dipulih|dipertingkat|pemulihan imej|jenis imej)\b/i.test((beforeItem.alt || '') + ' ' + (afterItem.alt || '') + ' ' + trimmedReply);
        var bLabel = isMalay ? 'Sebelum · Asal' : 'Before · Original';
        var aLabel = isMalay ? 'Selepas · Dipertingkat' : 'After · Enhanced';
        var bTag = isMalay ? 'Asal' : 'Original';
        var aTag = isMalay ? 'Dipertingkat' : 'Enhanced';
        htmlBlocks.push(
          '<div class="a2ui-ba-grid" data-arkib-compare-rendered="1">' +
            '<div class="a2ui-ba-card">' +
              '<div class="a2ui-ba-head"><span>' + escMd(bLabel) + '</span><span class="a2ui-ba-tag">' + escMd(bTag) + '</span></div>' +
              '<div class="a2ui-ba-stage"><a href="' + escMd(beforeItem.url) + '" target="_blank" rel="noopener noreferrer" style="display:block;"><img src="' + escMd(beforeItem.url) + '" alt="' + escMd(bLabel) + '" data-ba-role="before" data-a2ui-ba-done="1" /></a></div>' +
            '</div>' +
            '<div class="a2ui-ba-card">' +
              '<div class="a2ui-ba-head"><span>' + escMd(aLabel) + '</span><span class="a2ui-ba-tag is-after">' + escMd(aTag) + '</span></div>' +
              '<div class="a2ui-ba-stage"><a href="' + escMd(afterItem.url) + '" target="_blank" rel="noopener noreferrer" style="display:block;"><img src="' + escMd(afterItem.url) + '" alt="' + escMd(aLabel) + '" data-ba-role="after" data-a2ui-ba-done="1" /></a></div>' +
            '</div>' +
          '</div>'
        );
        pendingGallery = [];
        return;
      }
      var cols = pendingGallery.length >= 2 ? 'repeat(auto-fit,minmax(220px,1fr))' : '1fr';
      var cards = pendingGallery.map(function (item) {
        var cap = item.alt
          ? '<div style="font-size:11.5px;font-weight:600;opacity:0.85;margin-bottom:5px;">' + escMd(item.alt) + '</div>'
          : '';
        return '<div style="padding:8px;border-radius:8px;border:1px solid rgba(148,163,184,0.28);background:rgba(15,23,42,0.22);">' +
          cap +
          '<a href="' + escMd(item.url) + '" target="_blank" rel="noopener noreferrer" style="display:block;">' +
            '<img src="' + escMd(item.url) + '" alt="' + escMd(item.alt) + '" data-a2ui-ba-done="1" style="width:100%;height:auto;max-height:340px;object-fit:contain;border-radius:6px;display:block;" />' +
          '</a>' +
        '</div>';
      }).join('');
      htmlBlocks.push('<div data-arkib-compare-rendered="1" style="display:grid;grid-template-columns:' + cols + ';gap:10px;margin:8px 0;">' + cards + '</div>');
      pendingGallery = [];
    }
    for (var li = 0; li < lines.length; li++) {
      var line = lines[li].trim();
      if (!line) {
        flushGallery();
        htmlBlocks.push('<div style="height:6px"></div>');
        continue;
      }
      var profileImgMatch = line.match(/^!\[([^\]]*)\]\((https?:\/\/[^\s)]+\/(?:public|staff)\/profile-photo\/[^\s)]+)\)$/);
      if (profileImgMatch) {
        flushGallery();
        htmlBlocks.push('<img src="' + escMd(profileImgMatch[2]) + '" alt="' + escMd(profileImgMatch[1]) + '" style="width:120px;max-width:120px;max-height:150px;object-fit:cover;object-position:top center;border-radius:10px;display:block;margin:6px 0 8px;border:1px solid rgba(255,255,255,0.12);" />');
        continue;
      }
      var genImgMatch = line.match(/^!\[([^\]]*)\]\(((?:https?:\/\/|\/|data:image\/)[^\s)]+)\)$/);
      if (genImgMatch) {
        pendingGallery.push({ alt: genImgMatch[1], url: genImgMatch[2] });
        continue;
      }
      flushGallery();
      var isHeading = /^#{1,4}\s+/.test(line);
      if (isHeading) line = line.replace(/^#{1,4}\s+/, '');
      var isBullet = /^[-*•]\s+/.test(line);
      if (isBullet) line = line.replace(/^[-*•]\s+/, '');
      var safe = escMd(line)
        .replace(/\[([^\]]+)\]\(((?:https?:\/\/|\/)[^\s)]+)\)/g, '<a href="$2" target="_blank" rel="noopener noreferrer" style="color:#38bdf8;text-decoration:underline;">$1</a>')
        .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
        .replace(/`([^`]+)`/g, '<code style="font-size:0.85em;padding:1px 5px;border-radius:4px;background:rgba(255,255,255,0.08);">$1</code>')
        .replace(/\*([^*]+)\*/g, '<em style="opacity:0.78;">$1</em>');
      if (isHeading) htmlBlocks.push('<div style="font-weight:600;font-size:14px;margin:2px 0 6px;">' + safe + '</div>');
      else if (isBullet) htmlBlocks.push('<div style="padding-left:12px;">• ' + safe + '</div>');
      else htmlBlocks.push('<div>' + safe + '</div>');
    }
    flushGallery();
    return htmlBlocks.join('');
  }

  function parseZeroFaceActionLabelsFromMarkdown(replyTxt) {
    var m = String(replyTxt || '').match(/(?:###\s*)?(?:What would you like to do with this image\?|Apa yang anda ingin lakukan dengan gambar ini\?)([\s\S]*)$/i);
    if (!m || !m[1]) return [];
    var labels = [];
    m[1].split(/\r?\n/).forEach(function (line) {
      var lm = line.trim().match(/^\d+\.\s+\*\*([^*]+)\*\*/);
      if (lm && lm[1]) labels.push(lm[1].trim());
    });
    return labels;
  }

  function buildZeroFaceActionChips(isEn, actionLabels) {
    var labels = (Array.isArray(actionLabels) && actionLabels.length) ? actionLabels : [];
    var wrap = document.createElement('div');
    wrap.className = 'arkib-zerof-actions';
    wrap.style.cssText = 'margin-top:10px;padding-top:8px;border-top:1px solid rgba(128,128,128,0.2);';
    if (!labels.length) return wrap;

    var heading = document.createElement('div');
    heading.style.cssText = 'font-weight:600;font-size:13px;margin-bottom:8px;';
    heading.textContent = isEn ? 'What would you like to do with this image?' : 'Apa yang anda ingin lakukan dengan gambar ini?';
    wrap.appendChild(heading);

    var row = document.createElement('div');
    row.style.cssText = 'display:flex;flex-wrap:wrap;gap:6px;';
    labels.forEach(function (lbl) {
      var chip = document.createElement('button');
      chip.type = 'button';
      chip.className = 'a2ui-cancel-btn';
      chip.setAttribute('data-arkib-zerof-chip', '1');
      chip.setAttribute('data-arkib-zerof-label', lbl);
      chip.setAttribute('data-arkib-zerof-lang', isEn ? 'en' : 'bm');
      chip.style.cssText = 'font-size:12px;padding:5px 10px;border-radius:999px;cursor:pointer;transition:opacity 0.15s,transform 0.12s;';
      chip.textContent = lbl;
      row.appendChild(chip);
    });
    wrap.appendChild(row);

    var hint = document.createElement('div');
    hint.style.cssText = 'margin-top:6px;font-size:12px;opacity:0.75;font-style:italic;';
    hint.textContent = isEn
      ? 'Or type any custom question about this image in the chat.'
      : 'Atau taip sebarang soalan tersuai tentang gambar ini dalam ruangan sembang.';
    wrap.appendChild(hint);
    return wrap;
  }

  // ─── Single Delegated Click Listener for Zero-Face Quick-Action Chips (direct multimodal POST + live progress) ───
  if (!window.__arkibZeroFaceChipDelegated) {
    window.__arkibZeroFaceChipDelegated = true;
    document.addEventListener('click', async function (ev) {
      var chip = ev.target && ev.target.closest ? ev.target.closest('button[data-arkib-zerof-chip="1"]') : null;
      if (!chip || chip.disabled) return;
      ev.preventDefault();
      ev.stopPropagation();

      var actionsWrap = chip.closest('.arkib-zerof-actions') || chip.parentElement;
      if (!actionsWrap) return;
      if (actionsWrap.getAttribute('data-arkib-zerof-busy') === '1') return;
      actionsWrap.setAttribute('data-arkib-zerof-busy', '1');

      var lbl = chip.getAttribute('data-arkib-zerof-label') || (chip.textContent || '').trim();
      var isEn = chip.getAttribute('data-arkib-zerof-lang') !== 'bm';
      var prompt = mapZeroFaceLabelToPrompt(lbl, isEn);

      var allChips = Array.prototype.slice.call(actionsWrap.querySelectorAll('button[data-arkib-zerof-chip="1"]'));
      var savedChips = allChips.map(function (c) {
        return {
          el: c,
          label: c.getAttribute('data-arkib-zerof-label') || (c.textContent || '').trim()
        };
      });
      allChips.forEach(function (c) {
        c.disabled = true;
        c.style.opacity = '0.55';
        c.style.cursor = 'not-allowed';
      });
      chip.style.opacity = '0.85';
      chip.textContent = isEn ? 'Analyzing…' : 'Menganalisis…';

      ensureArkibConsentPulseStyle();

      var zfActionKey = normalizeArkibActionKey(lbl);
      var zfCardKey = actionsWrap.getAttribute('data-arkib-card-key') || '';
      if (!zfCardKey) {
        var zfMsgWrap = actionsWrap.closest('[data-testid*="message"], .message-render, .agent-turn, article, .group');
        zfCardKey = computeArkibInlineCardKey(zfMsgWrap, actionsWrap.parentElement, 'zf');
        actionsWrap.setAttribute('data-arkib-card-key', zfCardKey);
      }
      var resBox = getOrCreateArkibActionPanel(actionsWrap, zfActionKey, 'arkib-zerof-action-result');

      var escHtml = function (s) {
        return String(s || '')
          .replace(/&/g, '&amp;')
          .replace(/</g, '&lt;')
          .replace(/>/g, '&gt;')
          .replace(/"/g, '&quot;')
          .replace(/'/g, '&#39;');
      };

      function showActionError(msg) {
        resBox.style.display = 'block';
        resBox.style.borderColor = 'rgba(239, 68, 68, 0.5)';
        resBox.style.background = 'rgba(239, 68, 68, 0.08)';
        resBox.style.color = '#fca5a5';
        resBox.innerHTML =
          '<div style="font-weight:600;font-size:13px;margin-bottom:4px;">' +
            escHtml(isEn ? 'Visual analysis failed' : 'Analisis visual gagal') +
          '</div>' +
          '<div style="font-size:12px;line-height:1.45;">' + escHtml(msg) + '</div>';
      }

      var startedAt = Date.now();
      function renderActionLoading(elapsedSec) {
        resBox.style.display = 'block';
        resBox.style.borderColor = 'rgba(148, 163, 184, 0.35)';
        resBox.style.background = 'rgba(148, 163, 184, 0.06)';
        resBox.style.color = '';
        var titleTxt = isEn
          ? ('Running "' + lbl + '"… (' + elapsedSec + 's)')
          : ('Menjalankan "' + lbl + '"… (' + elapsedSec + 's)');
        var subTxt = isEn
          ? 'Local CPU vision inference (qwen3-vl) is analyzing the uploaded photograph. This typically takes 10–40s.'
          : 'Inferens penglihatan CPU tempatan (qwen3-vl) sedang menganalisis foto yang dimuat naik. Ini biasanya mengambil masa 10–40s.';
        resBox.innerHTML =
          '<div style="display:flex;align-items:center;gap:8px;font-weight:600;font-size:13px;margin-bottom:4px;">' +
            '<span style="width:8px;height:8px;border-radius:999px;background:#38bdf8;display:inline-block;flex-shrink:0;animation:arkibConsentPulse 1.2s ease-in-out infinite;"></span>' +
            '<span>' + escHtml(titleTxt) + '</span>' +
          '</div>' +
          '<div style="font-size:12px;opacity:0.8;line-height:1.45;">' + escHtml(subTxt) + '</div>';
      }
      renderActionLoading(0);
      var progressTimer = setInterval(function () {
        var sec = Math.max(1, Math.floor((Date.now() - startedAt) / 1000));
        renderActionLoading(sec);
      }, 1000);

      var abortCtrl = (typeof AbortController === 'function') ? new AbortController() : null;
      var timeoutId = setTimeout(function () {
        if (abortCtrl) abortCtrl.abort();
      }, 95000);

      try {
        var dataUri = await extractLastUploadedImageDataUri(abortCtrl ? abortCtrl.signal : undefined);
        if (!dataUri) {
          showActionError(isEn
            ? 'No uploaded image was found in this conversation. Please re-attach the photo and try again.'
            : 'Tiada imej muat naik ditemui dalam perbualan ini. Sila lampirkan semula foto dan cuba lagi.');
          return;
        }
        var parts = [
          { type: 'text', text: prompt },
          { type: 'image_url', image_url: { url: dataUri } }
        ];
        var apiOrigin = (window.__arkibShared && window.__arkibShared.API_ORIGIN) ||
          (window.location.protocol + '//' + window.location.hostname + ':8005');
        var zfParentConsentWrap = actionsWrap.closest('.arkib-guest-consent-wrap');
        var zfConsentToken = zfParentConsentWrap ? (zfParentConsentWrap.getAttribute('data-arkib-consent-token') || '') : '';
        var zfHeaders = {
          'Content-Type': 'application/json',
          'X-Arkib-Guest-Consent': 'true',
          'X-Arkib-Consent-Version': 'v1'
        };
        if (zfConsentToken) {
          zfHeaders['X-Arkib-Consent-Token'] = zfConsentToken;
        }
        var r = await fetch(apiOrigin + '/v1/chat/completions', {
          method: 'POST',
          credentials: 'include',
          signal: abortCtrl ? abortCtrl.signal : undefined,
          headers: zfHeaders,
          body: JSON.stringify({
            model: 'arkib-orchestrator',
            stream: false,
            messages: [{ role: 'user', content: parts }]
          })
        });
        if (!r.ok) {
          throw new Error('ArkibVision server returned HTTP ' + r.status);
        }
        var rawBody = await r.text();
        var j = null;
        try {
          j = rawBody ? JSON.parse(rawBody) : null;
        } catch (_parseErr) {
          throw new Error(isEn ? 'Unexpected non-JSON response from server.' : 'Respons tidak sah daripada pelayan.');
        }
        var replyTxt = (j && j.choices && j.choices[0] && j.choices[0].message && j.choices[0].message.content) || '';
        if (!replyTxt.trim()) {
          throw new Error(isEn ? 'Empty analysis response from server.' : 'Jawapan analisis kosong daripada pelayan.');
        }
        var elapsedTotal = Math.max(1, Math.round((Date.now() - startedAt) / 1000));
        renderArkibCompletedActionPanel(resBox, lbl, elapsedTotal, replyTxt);
        saveArkibInlineActionResult(getArkibConvIdFromLocation(), zfCardKey, {
          actionKey: zfActionKey,
          title: lbl,
          elapsedSec: elapsedTotal,
          rawMarkdown: replyTxt,
          lang: isEn ? 'en' : 'bm'
        });
      } catch (err) {
        var isTimeout = !!(err && err.name === 'AbortError');
        var errMsg = isTimeout
          ? (isEn
              ? 'Request timed out while running local CPU vision inference. Please try again in a few seconds.'
              : 'Permintaan melebihi had masa semasa inferens penglihatan CPU tempatan. Sila cuba lagi dalam beberapa saat.')
          : ((err && err.message) ? err.message : String(err || 'Unknown error'));
        showActionError(errMsg);
      } finally {
        clearInterval(progressTimer);
        clearTimeout(timeoutId);
        actionsWrap.removeAttribute('data-arkib-zerof-busy');
        savedChips.forEach(function (item) {
          item.el.disabled = false;
          item.el.style.opacity = '';
          item.el.style.cursor = 'pointer';
          item.el.textContent = item.label;
        });
      }
    }, true);
  }

  // ─── Single Delegated Click Listener for Guest Face-Match Consent Button ───
  if (!window.__arkibGuestConsentDelegated) {
    window.__arkibGuestConsentDelegated = true;
    document.addEventListener('click', async function (ev) {
      var btn = ev.target && ev.target.closest ? ev.target.closest('button') : null;
      if (!btn || btn.disabled) return;
      var btnTxt = (btn.textContent || '').replace(/\s+/g, ' ').trim();
      var isConsentBtn = btn.getAttribute('data-arkib-guest-consent') === '1' ||
        btn.classList.contains('arkib-guest-consent-btn') ||
        (/I\s+Consent\s*[—-]\s*Check\s+Face\s+Match/i.test(btnTxt)) ||
        (/Saya\s+Bersetuju\s*[—-]\s*Semak\s+Padanan\s+Wajah/i.test(btnTxt));
      if (!isConsentBtn) return;

      ev.preventDefault();
      ev.stopPropagation();

      var isEnConsent = btn.getAttribute('data-arkib-consent-lang') === 'en' || /I\s+Consent/i.test(btnTxt);
      var origLabel = isEnConsent ? 'I Consent — Check Face Match' : 'Saya Bersetuju — Semak Padanan Wajah';
      var wrap = btn.closest('.arkib-guest-consent-wrap') || btn.parentElement;
      var cRes = wrap ? wrap.querySelector('.arkib-guest-consent-result') : null;
      if (!cRes && wrap) {
        cRes = document.createElement('div');
        cRes.className = 'arkib-guest-consent-result';
        cRes.style.cssText = 'display:none;padding:10px 12px;border-radius:8px;border:1px solid rgba(128,128,128,0.28);font-size:13px;line-height:1.55;white-space:pre-wrap;';
        wrap.appendChild(cRes);
      }

      function showConsentError(msg) {
        btn.disabled = false;
        btn.textContent = isEnConsent ? 'Retry' : 'Cuba Semula';
        btn.style.opacity = '';
        btn.style.background = '';
        btn.style.border = '';
        btn.style.color = '';
        if (cRes) {
          cRes.style.display = 'block';
          cRes.style.borderColor = 'rgba(239, 68, 68, 0.45)';
          cRes.style.color = '#fca5a5';
          cRes.style.whiteSpace = 'normal';
          cRes.textContent = msg;
        }
      }

      if (!document.getElementById('arkib-consent-pulse-style')) {
        var pStyle = document.createElement('style');
        pStyle.id = 'arkib-consent-pulse-style';
        pStyle.textContent = '@keyframes arkibConsentPulse{0%,100%{opacity:1;transform:scale(1)}50%{opacity:0.35;transform:scale(0.82)}}';
        document.head.appendChild(pStyle);
      }

      btn.disabled = true;
      btn.style.opacity = '';
      btn.style.background = '';
      btn.style.border = '';
      btn.style.color = '';
      btn.textContent = isEnConsent ? 'Checking face match…' : 'Menyemak padanan wajah…';

      var checkStartedAt = Date.now();
      function renderConsentLoading(elapsedSec) {
        if (!cRes) return;
        cRes.style.display = 'block';
        cRes.style.borderColor = 'rgba(148, 163, 184, 0.35)';
        cRes.style.color = '';
        cRes.style.whiteSpace = 'normal';
        var titleTxt = elapsedSec >= 2
          ? (isEnConsent
              ? ('Still working… (' + elapsedSec + 's) — generating a visual description locally.')
              : ('Masih memproses… (' + elapsedSec + 's) — menjana penerangan visual secara tempatan.'))
          : (isEnConsent ? 'Checking your image…' : 'Menyemak gambar anda…');
        var subTxt = isEnConsent
          ? 'Step 1: Scanning for a human face against public archive records. If no human face is found, local AI will describe the image instead (first check can take ~10–30s on CPU).'
          : 'Langkah 1: Mengimbas wajah manusia berbanding rekod arkib awam. Jika tiada wajah manusia dikesan, AI tempatan akan menerangkan gambar ini (semakan pertama mungkin mengambil masa ~10–30s pada CPU).';
        cRes.innerHTML =
          '<div style="display:flex;align-items:center;gap:8px;font-weight:600;font-size:13px;margin-bottom:4px;">' +
            '<span style="width:8px;height:8px;border-radius:999px;background:#38bdf8;display:inline-block;flex-shrink:0;animation:arkibConsentPulse 1.2s ease-in-out infinite;"></span>' +
            '<span>' + titleTxt + '</span>' +
          '</div>' +
          '<div style="font-size:12px;opacity:0.8;line-height:1.45;">' + subTxt + '</div>';
      }
      renderConsentLoading(0);
      var progressTimer = setInterval(function () {
        var sec = Math.max(1, Math.floor((Date.now() - checkStartedAt) / 1000));
        renderConsentLoading(sec);
      }, 1000);

      var completedOk = false;
      var abortCtrl = (typeof AbortController === 'function') ? new AbortController() : null;
      var timeoutId = setTimeout(function () {
        if (abortCtrl) abortCtrl.abort();
      }, 68000);

      try {
        var imgs = Array.prototype.slice.call(document.querySelectorAll('main img[src]')).filter(function (im) {
          var s = im.getAttribute('src') || '';
          return s && !/favicon|avatar|icon|logo|\/public\/profile-photo\/|\/staff\/profile-photo\//i.test(s);
        });
        var lastImg = imgs.length ? imgs[imgs.length - 1] : null;
        if (!lastImg) {
          showConsentError(isEnConsent
            ? 'No uploaded image was found in this conversation. Please re-attach the photo and try again.'
            : 'Tiada imej muat naik ditemui dalam perbualan ini. Sila lampirkan semula foto dan cuba lagi.');
          return;
        }
        var dataUri = '';
        var src = lastImg.getAttribute('src') || '';
        if (src.indexOf('data:image/') === 0) {
          dataUri = src;
        } else {
          var fResp = await fetch(src, { credentials: 'include', signal: abortCtrl ? abortCtrl.signal : undefined });
          if (!fResp.ok) {
            throw new Error('Could not read uploaded image (HTTP ' + fResp.status + ')');
          }
          var blob = await fResp.blob();
          dataUri = await new Promise(function (resolve, reject) {
            var fr = new FileReader();
            fr.onloadend = function () { resolve(fr.result || ''); };
            fr.onerror = function () { reject(new Error('Failed to encode uploaded image')); };
            fr.readAsDataURL(blob);
          });
        }
        if (!dataUri) {
          showConsentError(isEnConsent ? 'Could not read the uploaded image.' : 'Tidak dapat membaca imej yang dimuat naik.');
          return;
        }
        var parts = [
          { type: 'text', text: isEnConsent ? 'Check this photo' : 'Semak foto ini' },
          { type: 'image_url', image_url: { url: dataUri } }
        ];
        var apiOrigin = (window.__arkibShared && window.__arkibShared.API_ORIGIN) ||
          (window.location.protocol + '//' + window.location.hostname + ':8005');
        var consentToken = btn.getAttribute('data-arkib-consent-token')
          || (wrap && wrap.getAttribute('data-arkib-consent-token'))
          || '';
        if (!consentToken) {
          try {
            var cParentBox = btn.closest('.arkib-reply-box, .agent-turn .markdown.prose.message-content, [data-testid*="message"], .agent-turn');
            var cRaw = (cParentBox && cParentBox.innerHTML ? cParentBox.innerHTML : '') + '\n' + (cParentBox && cParentBox.textContent ? cParentBox.textContent : '');
            var cMatch = cRaw.match(/<!--\s*ARKIB_CONSENT:([A-Za-z0-9._-]+)\s*-->/i);
            if (cMatch && cMatch[1]) consentToken = cMatch[1].trim();
          } catch (_) {}
        }
        var consentHeaders = {
          'Content-Type': 'application/json',
          'X-Arkib-Guest-Consent': 'true',
          'X-Arkib-Consent-Version': 'v1'
        };
        if (consentToken) {
          consentHeaders['X-Arkib-Consent-Token'] = consentToken;
        }
        var r = await fetch(apiOrigin + '/v1/chat/completions', {
          method: 'POST',
          credentials: 'include',
          signal: abortCtrl ? abortCtrl.signal : undefined,
          headers: consentHeaders,
          body: JSON.stringify({
            model: 'arkib-orchestrator',
            stream: false,
            messages: [{ role: 'user', content: parts }]
          })
        });
        if (!r.ok) {
          throw new Error('ArkibVision server returned HTTP ' + r.status);
        }
        var rawBody = await r.text();
        var j = null;
        try {
          j = rawBody ? JSON.parse(rawBody) : null;
        } catch (_parseErr) {
          throw new Error(isEnConsent ? 'Unexpected non-JSON response from server.' : 'Respons tidak sah daripada pelayan.');
        }
        var replyTxt = (j && j.choices && j.choices[0] && j.choices[0].message && j.choices[0].message.content) || '';
        if (!replyTxt.trim()) {
          throw new Error(isEnConsent ? 'Empty verification response from server.' : 'Jawapan semakan kosong daripada pelayan.');
        }
        // If server returned a fresh consent gate (e.g., 5-minute HMAC token expired), store the new token and prompt re-click
        var refreshedTokMatch = replyTxt.match(/<!--\s*ARKIB_CONSENT:([A-Za-z0-9._-]+)\s*-->/i);
        if (refreshedTokMatch && refreshedTokMatch[1] && /Confirm consent before proceeding|Sahkan persetujuan sebelum meneruskan/i.test(replyTxt)) {
          var freshTok = refreshedTokMatch[1].trim();
          btn.setAttribute('data-arkib-consent-token', freshTok);
          if (wrap) wrap.setAttribute('data-arkib-consent-token', freshTok);
          showConsentError(isEnConsent
            ? 'Consent session expired (5-minute limit). A fresh consent token has been issued — click the button again to confirm.'
            : 'Sesi persetujuan telah tamat tempoh (had 5 minit). Token persetujuan baharu telah dijana — klik butang sekali lagi untuk mengesahkan.');
          btn.textContent = origLabel;
          completedOk = true;
          return;
        }
        var isZeroFace = /No human face detected|Tiada wajah manusia dikesan|No face detected|Tiada wajah dikesan/i.test(replyTxt);
        var isVlmFallback = /temporarily unavailable|tidak tersedia buat masa ini/i.test(replyTxt);
        var savedDynamicLabels = [];
        if (cRes) {
          cRes.style.display = 'block';
          cRes.style.borderColor = isZeroFace ? 'rgba(245, 158, 11, 0.45)' : 'rgba(16, 163, 127, 0.35)';
          cRes.style.color = '';
          cRes.style.whiteSpace = 'normal';
          var escMd = function (s) {
            return String(s || '')
              .replace(/&/g, '&amp;')
              .replace(/</g, '&lt;')
              .replace(/>/g, '&gt;')
              .replace(/"/g, '&quot;')
              .replace(/'/g, '&#39;');
          };
          // Omit trailing Next Steps list and hidden SDUI/consent envelopes inside the compact inline consent result box;
          // for zero-face non-human images, replace the plain list with clickable quick-action chips.
          var trimmedReply = replyTxt
            .replace(/<!--\s*ARKIB_(?:UI|CONSENT):[\s\S]*?-->/gi, '')
            .replace(/\n+(?:###\s*)?(?:Next Steps|Langkah Seterusnya)[\s\S]*$/i, '')
            .replace(/\n+(?:###\s*)?(?:What would you like to do with this image\?|Apa yang anda ingin lakukan dengan gambar ini\?)[\s\S]*$/i, '')
            .trim();
          var htmlLines = trimmedReply.split(/\r?\n/).map(function (rawLine) {
            var line = rawLine.trim();
            if (!line) return '<div style="height:6px"></div>';
            var imgMatch = line.match(/^!\[([^\]]*)\]\((https?:\/\/[^\s)]+\/(?:public|staff)\/profile-photo\/[^\s)]+)\)$/);
            if (imgMatch) {
              return '<img src="' + escMd(imgMatch[2]) + '" alt="' + escMd(imgMatch[1]) + '" style="width:120px;max-width:120px;max-height:150px;object-fit:cover;object-position:top center;border-radius:10px;display:block;margin:6px 0 8px;border:1px solid rgba(255,255,255,0.12);" />';
            }
            var isHeading = /^###\s+/.test(line);
            if (isHeading) line = line.replace(/^###\s+/, '');
            var isBullet = /^-\s+/.test(line);
            if (isBullet) line = line.replace(/^-\s+/, '');
            var safe = escMd(line)
              .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
              .replace(/`([^`]+)`/g, '<code style="font-size:0.85em;padding:1px 5px;border-radius:4px;background:rgba(255,255,255,0.08);">$1</code>')
              .replace(/\*([^*]+)\*/g, '<em style="opacity:0.78;">$1</em>');
            if (isHeading) return '<div style="font-weight:600;font-size:14px;margin:2px 0 6px;">' + safe + '</div>';
            if (isBullet) return '<div style="padding-left:12px;">• ' + safe + '</div>';
            return '<div>' + safe + '</div>';
          });
          cRes.innerHTML = htmlLines.join('');
          if (isVlmFallback) {
            var warmNote = document.createElement('div');
            warmNote.style.cssText = 'margin-top:6px;font-size:12px;opacity:0.8;font-style:italic;';
            warmNote.textContent = isEnConsent
              ? 'Local vision model may still be warming up — try clicking Retry in a few seconds.'
              : 'Model penglihatan tempatan mungkin masih memanas — cuba klik Cuba Semula dalam beberapa saat.';
            cRes.appendChild(warmNote);
          } else if (isZeroFace) {
            savedDynamicLabels = parseZeroFaceActionLabelsFromMarkdown(replyTxt);
            if (savedDynamicLabels.length) {
              var zfConsentWrap = buildZeroFaceActionChips(isEnConsent, savedDynamicLabels);
              var zfConsentMsg = wrap && wrap.closest ? wrap.closest('[data-testid*="message"], .message-render, .agent-turn, article, .group') : null;
              var zfConsentKey = computeArkibInlineCardKey(zfConsentMsg, cRes, 'zf');
              zfConsentWrap.setAttribute('data-arkib-card-key', zfConsentKey);
              cRes.appendChild(zfConsentWrap);
              rehydrateArkibInlineResultsStack(zfConsentWrap, getArkibConvIdFromLocation(), zfConsentKey, 'arkib-zerof-action-result');
            }
          }
        }
        completedOk = true;
        if (isVlmFallback) {
          btn.disabled = false;
          btn.textContent = isEnConsent ? 'Retry' : 'Cuba Semula';
          applyMutedConsentBtnStyle(btn, false);
        } else if (isZeroFace) {
          btn.disabled = false;
          btn.textContent = isEnConsent ? 'Check Again' : 'Semak Semula';
          applyMutedConsentBtnStyle(btn, true);
        } else {
          btn.textContent = isEnConsent ? 'Consent Recorded' : 'Persetujuan Direkodkan';
          applyMutedConsentBtnStyle(btn, false);
        }
        if (wrap && cRes && !isVlmFallback) {
          var parentMsgWrap = wrap.closest('[data-testid*="message"], .message-render, .agent-turn, article, .group') || wrap;
          saveConsentCacheEntry(wrap, parentMsgWrap, {
            html: cRes.innerHTML,
            resultType: isZeroFace ? 'zero_face' : 'face_match',
            btnLabel: btn.textContent,
            btnDisabled: !!btn.disabled,
            btnMuted: !!isZeroFace,
            isEn: isEnConsent,
            actionLabels: savedDynamicLabels
          });
        }
      } catch (err) {
        var isTimeout = !!(err && err.name === 'AbortError');
        var errMsg = isTimeout
          ? (isEnConsent ? 'Request timed out. Local vision model may still be warming up — try clicking Retry in a few seconds.' : 'Permintaan melebihi had masa. Model penglihatan tempatan mungkin masih memanas — cuba klik Cuba Semula dalam beberapa saat.')
          : ((err && err.message) ? err.message : String(err || 'Unknown error'));
        showConsentError((isEnConsent ? 'Face check failed: ' : 'Semakan wajah gagal: ') + errMsg);
      } finally {
        clearInterval(progressTimer);
        clearTimeout(timeoutId);
        if (!completedOk) {
          btn.disabled = false;
          btn.textContent = isEnConsent ? 'Retry' : 'Cuba Semula';
        }
      }
    }, true);
  }

  // ─── Minimalist Role-Aware Prompt Suggestions on Empty /c/new Chat (prompt-kit style) ───
  var psState = {
    isStaff: false,
    checkedAt: 0,
    activeCat: 'all',
    checking: false
  };

  function psApiOrigin() {
    return (window.__arkibShared && window.__arkibShared.API_ORIGIN) ||
      (window.location.protocol + '//' + window.location.hostname + ':8005');
  }

  function refreshPromptSuggestionRole(force) {
    var now = Date.now();
    if (!force && (psState.checking || (now - psState.checkedAt) < 20000)) return;
    psState.checking = true;
    fetch(psApiOrigin() + '/admin/api/session', { credentials: 'include' })
      .then(function (r) { return r.ok ? r.json() : {}; })
      .then(function (d) {
        var nextStaff = !!(d && d.authenticated);
        psState.checkedAt = Date.now();
        if (nextStaff !== psState.isStaff) {
          psState.isStaff = nextStaff;
          var existing = document.getElementById('arkib-prompt-suggestions');
          if (existing) existing.remove();
          syncEmptyChatPromptSuggestions();
        }
      })
      .catch(function () {})
      .finally(function () { psState.checking = false; });
  }

  window.addEventListener('arkib-admin-auth-changed', function (ev) {
    psState.isStaff = !!(ev && ev.detail && ev.detail.authed);
    psState.checkedAt = Date.now();
    var existing = document.getElementById('arkib-prompt-suggestions');
    if (existing) existing.remove();
    syncEmptyChatPromptSuggestions();
  });

  function getPromptSuggestionCatalog(isStaff) {
    var isBmUi = /^ms\b/i.test(String(window.__lcBootLang || ''));
    if (isStaff) {
      return isBmUi ? [
        { cat: 'archive', label: 'Siapa [Nama]?', prompt: 'Siapa [Nama]?', requiresAttachment: false, attachHint: 'Gantikan [Nama], kemudian tekan Enter' },
        { cat: 'archive', label: 'Semua foto tersimpan [Nama]', prompt: 'Semua foto tersimpan [Nama]', requiresAttachment: false, attachHint: 'Gantikan [Nama], kemudian tekan Enter' },
        { cat: 'archive', label: 'Foto arkib [Peristiwa / Tempat]', prompt: 'Foto arkib [Peristiwa / Tempat]', requiresAttachment: false, attachHint: 'Gantikan [Peristiwa / Tempat], kemudian tekan Enter' },
        { cat: 'archive', label: 'Kenal pasti individu dalam foto', prompt: 'Kenal pasti individu dalam foto ini', requiresAttachment: true, attachHint: 'Lampirkan foto, kemudian tekan Hantar' },
        { cat: 'jawi', label: 'Baca teks dalam gambar', prompt: 'Baca dan ekstrak semua teks yang kelihatan dalam gambar ini.', requiresAttachment: true, attachHint: 'Lampirkan gambar, kemudian tekan Hantar' },
        { cat: 'jawi', label: 'Tukar Jawi ke Rumi', prompt: 'Baca dan tukarkan tulisan Jawi dalam gambar ini ke Rumi.', requiresAttachment: true, attachHint: 'Lampirkan gambar, kemudian tekan Hantar' },
        { cat: 'docs', label: 'Ringkaskan dokumen', prompt: 'Ringkaskan isi penting dokumen yang dimuat naik ini.', requiresAttachment: true, attachHint: 'Lampirkan dokumen, kemudian tekan Hantar' },
        { cat: 'docs', label: 'Tarikh & maklumat penting', prompt: 'Senaraikan tarikh penting, nama, dan maklumat utama dalam dokumen ini.', requiresAttachment: true, attachHint: 'Lampirkan dokumen, kemudian tekan Hantar' },
        { cat: 'restore', label: 'Pulih & tajamkan foto', prompt: 'Pulihkan dan tajamkan foto yang dimuat naik ini', requiresAttachment: true, attachHint: 'Lampirkan foto, kemudian tekan Hantar' }
      ] : [
        { cat: 'archive', label: 'Who is [Name]?', prompt: 'Who is [Name]?', requiresAttachment: false, attachHint: 'Type over [Name] and press Enter' },
        { cat: 'archive', label: 'All stored photos of [Name]', prompt: 'Show all stored photos of [Name]', requiresAttachment: false, attachHint: 'Type over [Name] and press Enter' },
        { cat: 'archive', label: 'Archive photos of [Event / Place]', prompt: 'Archive photos of [Event / Place]', requiresAttachment: false, attachHint: 'Type over [Event / Place] and press Enter' },
        { cat: 'archive', label: 'Identify person in photo', prompt: 'Identify the person in this photo', requiresAttachment: true, attachHint: 'Attach a photo, then press Send' },
        { cat: 'jawi', label: 'Read text from image', prompt: 'Read and extract all visible text from this image.', requiresAttachment: true, attachHint: 'Attach an image, then press Send' },
        { cat: 'jawi', label: 'Transliterate Jawi to Rumi', prompt: 'Read and transliterate Jawi text from this image to Rumi', requiresAttachment: true, attachHint: 'Attach an image, then press Send' },
        { cat: 'docs', label: 'Summarize document', prompt: 'Summarize the main points of this uploaded document.', requiresAttachment: true, attachHint: 'Attach a document, then press Send' },
        { cat: 'docs', label: 'Key dates & details', prompt: 'List the key dates, names, and main details in this document.', requiresAttachment: true, attachHint: 'Attach a document, then press Send' },
        { cat: 'restore', label: 'Restore & sharpen photo', prompt: 'Restore and sharpen this uploaded photograph', requiresAttachment: true, attachHint: 'Attach a photograph, then press Send' }
      ];
    }
    return isBmUi ? [
      { cat: 'archive', label: 'Siapa [Nama]?', prompt: 'Siapa [Nama]?', requiresAttachment: false, attachHint: 'Gantikan [Nama], kemudian tekan Enter' },
      { cat: 'archive', label: 'Foto awam [Nama]', prompt: 'Foto awam [Nama]', requiresAttachment: false, attachHint: 'Gantikan [Nama], kemudian tekan Enter' },
      { cat: 'archive', label: 'Foto arkib [Peristiwa / Tempat]', prompt: 'Foto arkib [Peristiwa / Tempat]', requiresAttachment: false, attachHint: 'Gantikan [Peristiwa / Tempat], kemudian tekan Enter' },
      { cat: 'jawi', label: 'Baca teks dalam gambar', prompt: 'Baca dan ekstrak semua teks yang kelihatan dalam gambar ini.', requiresAttachment: true, attachHint: 'Lampirkan gambar, kemudian tekan Hantar' },
      { cat: 'jawi', label: 'Tukar Jawi ke Rumi', prompt: 'Baca dan tukarkan tulisan Jawi dalam gambar ini ke Rumi.', requiresAttachment: true, attachHint: 'Lampirkan gambar, kemudian tekan Hantar' },
      { cat: 'docs', label: 'Ringkaskan dokumen', prompt: 'Ringkaskan isi penting dokumen yang dimuat naik ini.', requiresAttachment: true, attachHint: 'Lampirkan dokumen, kemudian tekan Hantar' },
      { cat: 'docs', label: 'Tarikh & maklumat penting', prompt: 'Senaraikan tarikh penting, nama, dan maklumat utama dalam dokumen ini.', requiresAttachment: true, attachHint: 'Lampirkan dokumen, kemudian tekan Hantar' },
      { cat: 'restore', label: 'Pulih & tajamkan foto', prompt: 'Pulihkan dan tajamkan foto yang dimuat naik ini', requiresAttachment: true, attachHint: 'Lampirkan foto, kemudian tekan Hantar' }
    ] : [
      { cat: 'archive', label: 'Who is [Name]?', prompt: 'Who is [Name]?', requiresAttachment: false, attachHint: 'Type over [Name] and press Enter' },
      { cat: 'archive', label: 'Public photos of [Name]', prompt: 'Public photos of [Name]', requiresAttachment: false, attachHint: 'Type over [Name] and press Enter' },
      { cat: 'archive', label: 'Archive photos of [Event / Place]', prompt: 'Archive photos of [Event / Place]', requiresAttachment: false, attachHint: 'Type over [Event / Place] and press Enter' },
      { cat: 'jawi', label: 'Read text from image', prompt: 'Read and extract all visible text from this image.', requiresAttachment: true, attachHint: 'Attach an image, then press Send' },
      { cat: 'jawi', label: 'Transliterate Jawi to Rumi', prompt: 'Read and transliterate Jawi text from this image to Rumi', requiresAttachment: true, attachHint: 'Attach an image, then press Send' },
      { cat: 'docs', label: 'Summarize document', prompt: 'Summarize the main points of this uploaded document.', requiresAttachment: true, attachHint: 'Attach a document, then press Send' },
      { cat: 'docs', label: 'Key dates & details', prompt: 'List the key dates, names, and main details in this document.', requiresAttachment: true, attachHint: 'Attach a document, then press Send' },
      { cat: 'restore', label: 'Restore & sharpen photo', prompt: 'Restore and sharpen this uploaded photograph', requiresAttachment: true, attachHint: 'Attach a photograph, then press Send' }
    ];
  }

  function isEmptyNewChatScreen() {
    var p = String(window.location.pathname || '').replace(/\/+$/, '') || '/';
    if (p !== '/' && p !== '/c/new') return false;
    var adminStage = document.getElementById('rf-admin-stage');
    if (adminStage && adminStage.style.display !== 'none') return false;
    if (document.querySelector('main .agent-turn, main [data-testid="message-item"], main [data-message-id], main .markdown.prose.message-content')) {
      return false;
    }
    return !!document.querySelector('main form');
  }

  function hidePromptSuggestionsSmoothly(el) {
    if (!el || el.dataset.hiding === '1') return;
    el.dataset.hiding = '1';
    el.classList.add('arkib-ps-hiding');
    setTimeout(function () {
      try { el.remove(); } catch (_) {}
    }, 200);
  }

  function syncEmptyChatPromptSuggestions() {
    var existing = document.getElementById('arkib-prompt-suggestions');
    if (!isEmptyNewChatScreen()) {
      if (existing) hidePromptSuggestionsSmoothly(existing);
      return;
    }
    refreshPromptSuggestionRole(false);
    if (existing) return;

    var form = document.querySelector('main form');
    if (!form || !form.parentNode) return;

    var root = document.createElement('div');
    root.id = 'arkib-prompt-suggestions';
    root.className = 'arkib-ps-root';
    root.style.cssText = 'overflow:visible;max-height:none;max-width:100%;box-sizing:border-box;';
    root.setAttribute('data-role', psState.isStaff ? 'staff' : 'guest');

    var isBmTabs = /^ms\b/i.test(String(window.__lcBootLang || ''));
    var cats = isBmTabs ? [
      { id: 'all', label: 'Semua' },
      { id: 'archive', label: 'Carian Arkib' },
      { id: 'jawi', label: 'Baca Teks' },
      { id: 'docs', label: 'Dokumen' },
      { id: 'restore', label: 'Pemuliharaan' }
    ] : [
      { id: 'all', label: 'All' },
      { id: 'archive', label: 'Archive Lookup' },
      { id: 'jawi', label: 'Read Text' },
      { id: 'docs', label: 'Documents' },
      { id: 'restore', label: 'Restoration' }
    ];

    function renderPs() {
      var items = getPromptSuggestionCatalog(psState.isStaff);
      var visible = psState.activeCat === 'all'
        ? items.slice(0, 5)
        : items.filter(function (x) { return x.cat === psState.activeCat; });

      root.innerHTML =
        '<div class="arkib-ps-head">' +
        '<span class="arkib-ps-title">What can I help you explore?</span>' +
        '<div class="arkib-ps-tabs" role="tablist" style="display:flex;flex-wrap:wrap;justify-content:center;gap:6px;max-width:100%;">' +
        cats.map(function (c) {
          var on = psState.activeCat === c.id;
          return '<button type="button" class="arkib-ps-tab' + (on ? ' is-active' : '') + '" data-ps-cat="' + c.id + '" role="tab" aria-selected="' + (on ? 'true' : 'false') + '">' + c.label + '</button>';
        }).join('') +
        '</div>' +
        '</div>' +
        '<div class="arkib-ps-chips" style="display:flex;flex-wrap:wrap;justify-content:center;gap:8px;max-width:100%;width:100%;overflow:visible;">' +
        visible.map(function (it, idx) {
          var badge = it.requiresAttachment ? '<span class="arkib-ps-attach" title="Requires file attachment">📎</span>' : '';
          return '<button type="button" class="arkib-ps-chip" data-ps-idx="' + idx + '" style="white-space:normal;max-width:100%;text-align:center;">' + badge + '<span>' + it.label + '</span></button>';
        }).join('') +
        '</div>' +
        '<div class="arkib-ps-hint" id="arkib-ps-hint" style="display:none"></div>';

      root.querySelectorAll('[data-ps-cat]').forEach(function (tb) {
        tb.onclick = function () {
          psState.activeCat = tb.getAttribute('data-ps-cat') || 'all';
          renderPs();
        };
      });
      root.querySelectorAll('[data-ps-idx]').forEach(function (cb) {
        cb.onclick = function () {
          var idx = parseInt(cb.getAttribute('data-ps-idx'), 10);
          var chosen = visible[idx];
          if (!chosen) return;
          // Always prefill composer ONLY (never auto-send) and highlight any [...] placeholder
          shDispatchPrompt(chosen.prompt, true);
          var hintEl = document.getElementById('arkib-ps-hint');
          if (hintEl) {
            if (chosen.attachHint) {
              hintEl.textContent = chosen.attachHint;
              hintEl.style.display = 'block';
            } else {
              hintEl.style.display = 'none';
            }
          }
        };
      });
    }

    renderPs();
    form.parentNode.insertBefore(root, form);
  }

  var shRaf = false;
  var shObs = new MutationObserver(function () {
    if (shRaf) return;
    shRaf = true;
    requestAnimationFrame(function () {
      shRaf = false;
      enhanceReplyBoxesWithShadcn();
      enhanceHumanReviewWordTables();
      mountComposerJawiKeyboard();
      syncEmptyChatPromptSuggestions();
    });
  });
  shObs.observe(document.documentElement, { childList: true, subtree: true });
  setTimeout(function () {
    enhanceReplyBoxesWithShadcn();
    enhanceHumanReviewWordTables();
    mountComposerJawiKeyboard();
    syncEmptyChatPromptSuggestions();
  }, 500);
})();
