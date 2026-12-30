# ~/.config/yt-dlp/plugins/faphouse/yt_dlp_plugins/extractor/faphouse.py

import re

from yt_dlp.extractor.common import InfoExtractor
from yt_dlp.networking.exceptions import HTTPError
from yt_dlp.utils import (
    ExtractorError,
    clean_html,
    float_or_none,
    int_or_none,
    traverse_obj,
    unescapeHTML,
    unified_strdate,
    url_or_none,
)


class FaphouseIE(InfoExtractor):
    IE_NAME = "faphouse"
    _HOST_RE = r'(?:faphouse\.com|fhaccess\.com)'
    _LOGIN_URL = "https://faphouse.com/#signin"
    _VALID_URL = r'''(?x)
        https?://(?:www\.)?''' + _HOST_RE + r'''/
        (?:[a-z]{2}(?:-[a-z]{2})?/)?   # optional locale prefix, e.g. /vi/ or /pt-br/
        (?:(?:videos?|watch))/
        (?P<id>[^/?#&]+)
    '''

    _M3U8_RE = r'(https?://[^\s"\'<>]+\.m3u8[^\s"\'<>]*)'
    _HEADERS = {
        "User-Agent": (
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) "
            "AppleWebKit/537.36 (KHTML, like Gecko) "
            "Chrome/147.0.0.0 Safari/537.36"
        ),
    }

    def _headers(self, url):
        return {
            **self._HEADERS,
            "Referer": url,
        }

    def _raise_if_country_blocked(self, cause):
        """
        Faphouse answers 451 with a "This content is unavailable in your
        country" page for videos withheld from the requesting IP's country.
        It is per video (the rest of the site keeps working) and signing in
        does not lift it. The decision is made on the IP alone, so a browser
        whose VPN is an *extension* plays the video while yt-dlp, which only
        borrows that browser's cookies and connects directly, is refused.
        """
        if isinstance(cause, HTTPError) and cause.status == 451:
            self.raise_geo_restricted(
                "Faphouse says this video is unavailable in the country "
                "this request came from (HTTP 451). yt-dlp connects directly: "
                "it uses the browser's cookies, not a browser extension's VPN")

    def _download_webpage_fallback(self, url, video_id):
        try:
            return self._download_webpage(
                url, video_id,
                headers=self._headers(url),
            )
        except ExtractorError as e:
            cause = getattr(e, "cause", None)
            self._raise_if_country_blocked(cause)
            # best-effort 404 check
            if not (cause and "404" in str(cause)):
                raise

        url_www = re.sub(r'^https?://(?:www\.)?', 'https://www.', url)
        return self._download_webpage(
            url_www, video_id,
            headers=self._headers(url_www),
        )

    def _extract_subtitles(self, webpage, video_id):
        """
        The player element carries every caption track as an HTML-escaped JSON
        attribute:

            data-el-subtitles="[{"label":"English (Auto-Generated)",
                                 "urls":{"vtt":"https://.../en_2.vtt"},
                                 "lang":"en","isOriginal":false}, ...]"

        Only rendered for accounts that can watch the video (guest pages report
        `hasSubtitles: null` and omit the player entirely). The .vtt files
        themselves are served without auth.
        """
        raw = self._search_regex(
            r'data-el-subtitles="([^"]+)"', webpage, "subtitles", default=None)
        if not raw:
            return {}

        tracks = self._parse_json(
            unescapeHTML(raw), video_id, fatal=False, errnote=None) or []

        subtitles = {}
        for track in tracks:
            lang = traverse_obj(track, "lang")
            if not lang:
                continue
            label = clean_html(traverse_obj(track, "label") or "").strip() or None
            for ext, sub_url in (traverse_obj(track, "urls") or {}).items():
                sub_url = url_or_none(sub_url)
                if not sub_url:
                    continue
                subtitles.setdefault(lang, []).append({
                    "url": sub_url,
                    "ext": ext,
                    "name": label,
                })
        return subtitles

    def _player_attr(self, webpage, name, default=None):
        """
        Read one `data-el-*` attribute off the player element. The page emits
        these both quoted and bare (`data-el-video-access-type=vr`), so accept
        either. Returns "" for a valueless attribute such as `data-el-vr`.
        """
        mobj = re.search(
            rf'data-el-{name}=(?:"([^"]*)"|\'([^\']*)\'|([^\s"\'<>]+))', webpage)
        if not mobj:
            return default
        return next((g for g in mobj.groups() if g is not None), default)

    def _extract_progressive_formats(self, webpage, video_id, url):
        """
        VR videos have no HLS manifest at all — the player is handed a plain
        map of progressive MP4 renditions instead:

            data-el-formats='{"720":"https://video-pr.xhcdn.com/.../720.mp4",
                              ...,
                              "4096":"https://.../4096.mp4"}'

        The key is the frame *height*; width is whatever the projection implies
        (8192x4096 for the 8K STEREO_180_LR rendition), so only height is
        claimed here. Codec varies across the ladder (H.264 low, HEVC high) and
        is left for the downloader to detect.
        """
        raw = self._search_regex(
            r'data-el-formats=([\'"])(.+?)\1',
            webpage, "formats", default=None, group=2)
        if not raw:
            return []

        rendition_urls = self._parse_json(
            unescapeHTML(raw), video_id, fatal=False, errnote=None) or {}

        vr_format = self._player_attr(webpage, "vr-format")

        formats = []
        for height, rendition_url in rendition_urls.items():
            rendition_url = url_or_none(rendition_url)
            if not rendition_url:
                continue
            formats.append({
                "url": rendition_url,
                "format_id": f"http-{height}",
                "height": int_or_none(height),
                "ext": "mp4",
                "protocol": "https",
                "format_note": f"VR {vr_format}" if vr_format else None,
                "http_headers": self._headers(url),
            })
        return formats

    def _extract_chapters(self, vstate, duration):
        """
        Faphouse calls chapters "actions": a flat list of `{label, time}` markers
        in the view-state blob, with no end times. Derive each end from the next
        marker (the last one runs to the end of the video), so a known duration is
        required. Adjacent markers sharing a label are merged — the site emits
        repeats for a position it returns to, which would otherwise produce
        consecutive identically-titled chapters.
        """
        duration = float_or_none(duration)
        if not duration:
            return None

        markers = []
        for action in traverse_obj(vstate, ("actionsData", "actions", ...)) or []:
            start = float_or_none(traverse_obj(action, "time"))
            title = clean_html(traverse_obj(action, "label") or "").strip()
            if start is None or not title or start >= duration:
                continue
            if markers and markers[-1]["title"] == title:
                continue
            markers.append({"start_time": start, "title": title})

        if not markers:
            return None

        markers.sort(key=lambda c: c["start_time"])

        # A non-zero first marker means the video opens with unlabelled footage;
        # `introDuration` names it when the site knows it is an intro.
        if markers[0]["start_time"] > 0:
            intro = float_or_none(traverse_obj(vstate, ("actionsData", "introDuration")))
            markers.insert(0, {
                "start_time": 0,
                "title": "Intro" if intro else "Start",
            })

        for chapter, nxt in zip(markers, markers[1:]):
            chapter["end_time"] = nxt["start_time"]
        markers[-1]["end_time"] = duration

        return markers

    def _real_extract(self, url):
        video_id = self._match_id(url)
        has_request_cookies = bool(self._get_cookies(url))
        webpage = self._download_webpage_fallback(url, video_id)

        title = (
            self._og_search_title(webpage, default=None)
            or self._html_search_meta(["twitter:title", "title"], webpage, default=None)
            or video_id
        )
        title = clean_html(title) or video_id

        # Extract channel/studio - use (?s) flag for DOTALL
        channel = self._search_regex(
            r'(?s)<a[^>]+class="[^"]*video-info-details__studio-link[^"]*"[^>]*>([^<]+)</a>',
            webpage, 'channel', default=None
        )
        if channel:
            channel = clean_html(channel).strip()

        # Extract description
        description = self._search_regex(
            r'(?s)<div[^>]+class="[^"]*video-info-details__description[^"]*"[^>]*>.*?<p>([^<]+)</p>',
            webpage, 'description', default=None
        )
        if description:
            description = clean_html(description).strip()

        thumbnail = (
            self._og_search_thumbnail(webpage, default=None)
            or self._html_search_meta(
                ["twitter:image", "twitter:image:src", "thumbnail", "thumbnailUrl"],
                webpage, default=None,
            )
        )
        thumbnail = url_or_none(thumbnail)

        # Extract cast/actors (vid-c vid-c_image links)
        cast = re.findall(
            r'(?s)<a[^>]+class="vid-c vid-c_image"[^>]*>.*?<span[^>]+class="[^"]*studio-seo-improvements__category-btn-title[^"]*"[^>]*>\s*([^<]+?)\s*</span>',
            webpage
        )
        if cast:
            cast = [clean_html(actor).strip() for actor in cast if actor.strip()]

        # Extract tags/categories (vid-c links, but NOT vid-c_image)
        tags = re.findall(
            r'<a\s+class="vid-c"\s+href="/c/[^"]+"[^>]*>([^<]+)<',
            webpage
        )
        if tags:
            tags = [clean_html(tag).strip() for tag in tags if tag.strip()]

        # Try common embedded JSON blobs first (Next/Nuxt/etc.)
        # Prefer yt-dlp helpers if present (version-dependent), else fallback to script-tag search.
        nextjs = None
        nuxt = None

        _search_next = getattr(self, "_search_nextjs_data", None)
        if callable(_search_next):
            # `fatal=False` still warns on recent yt-dlp; use an explicit default to stay quiet.
            nextjs = _search_next(webpage, video_id, default={})

        _search_nuxt = getattr(self, "_search_nuxt_data", None)
        if callable(_search_nuxt):
            nuxt = _search_nuxt(webpage, video_id, fatal=False)

        # Fallback to generic JSON search, but:
        #  - match actual Next.js embedding (<script id="__NEXT_DATA__" ...>{...}</script>)
        #  - stay quiet when absent (default={})
        if not nextjs:
            nextjs = self._search_json(
                r'<script[^>]+id="__NEXT_DATA__"[^>]*>\s*',
                webpage, "next data", video_id,
                end_pattern=r'\s*</script>',
                default={},
                fatal=False,
            )

        if not nuxt:
            nuxt = self._search_json(
                r'window\.__NUXT__\s*=\s*',
                webpage, "nuxt data", video_id,
                end_pattern=r'</script>',
                default={},
                fatal=False,
            )

        view_state = self._search_json(
            r'<script[^>]+id="view-state-data"[^>]*>\s*',
            webpage, "view state data", video_id,
            end_pattern=r'\s*</script>',
            default={},
            fatal=False,
        )

        paywall = self._search_json(
            r'<script[^>]+id="video-paywall"[^>]*>\s*',
            webpage, "video paywall data", video_id,
            end_pattern=r'\s*</script>',
            default={},
            fatal=False,
        )

        # Structured metadata from the embedded view-state blob. This is present even
        # for paywalled videos the current account cannot watch, and is more reliable
        # than the HTML regexes above, so use it to fill any gaps.
        vstate = traverse_obj(view_state, ("video", {dict})) or {}

        channel = channel or traverse_obj(vstate, "studioName")
        if not cast:
            cast = [
                clean_html(name).strip()
                for name in traverse_obj(vstate, ("pornstarNames", ...)) or []
                if name and name.strip()
            ]
        duration = int_or_none(traverse_obj(vstate, "duration"))
        vr_format = self._player_attr(webpage, "vr-format")
        upload_date = unified_strdate(traverse_obj(vstate, "publishedAt"))

        data = nextjs or nuxt or view_state or paywall or {}

        # Best-effort traversal for an HLS URL in those blobs (try common shapes first)
        m3u8 = (
            traverse_obj(data, ("props", "pageProps", ..., "sources", ..., "src"), get_all=False)
            or traverse_obj(data, ("props", "pageProps", ..., "hls"), get_all=False)
            or traverse_obj(data, ("props", "pageProps", ..., "m3u8"), get_all=False)
            or traverse_obj(data, ("state", ..., "sources", ..., "src"), get_all=False)
            or traverse_obj(data, (..., "sources", ..., "src"), get_all=False)
            or traverse_obj(data, (..., "hls"), get_all=False)
            or traverse_obj(data, (..., "m3u8"), get_all=False)
            or traverse_obj(view_state, (..., "sources", ..., "src"), get_all=False)
            or traverse_obj(view_state, (..., "hls"), get_all=False)
            or traverse_obj(view_state, (..., "m3u8"), get_all=False)
            or traverse_obj(paywall, (..., "sources", ..., "src"), get_all=False)
            or traverse_obj(paywall, (..., "hls"), get_all=False)
            or traverse_obj(paywall, (..., "m3u8"), get_all=False)
        )
        m3u8 = url_or_none(m3u8)

        # Fallback: brute regex for any m3u8 in HTML
        if not m3u8:
            m3u8 = url_or_none(self._search_regex(self._M3U8_RE, webpage, "m3u8 url", default=None))

        # Page-level caption tracks (all 22 languages); the HLS manifest may also
        # declare its own, so both are merged below.
        subtitles = self._extract_subtitles(webpage, video_id)

        formats = []
        if m3u8:
            hls_formats, m3u8_subs = self._extract_m3u8_formats_and_subtitles(
                m3u8,
                video_id,
                ext="mp4",
                m3u8_id="hls",
                headers=self._headers(url),
                fatal=False,
            )
            formats.extend(hls_formats)
            self._merge_subtitles(m3u8_subs, target=subtitles)

        # VR pages ship progressive MP4s and no manifest; ordinary pages may
        # carry both, so this is additive rather than a fallback.
        formats.extend(self._extract_progressive_formats(webpage, video_id, url))

        if not formats:
            # No playable stream. This is expected for paywalled videos the current
            # account cannot watch. The page still carries full metadata, so emit it
            # rather than aborting: raise_no_formats() honours --ignore-no-formats-error,
            # letting `--skip-download --ignore-no-formats-error` (or --write-info-json)
            # capture the metadata, while still failing by default when a download was
            # actually intended.
            is_guest = traverse_obj(paywall, ("user", "isGuest", {bool}))
            user = traverse_obj(view_state, ("user", {dict})) or {}
            if is_guest is None and "currentUserId" in user:
                is_guest = user["currentUserId"] is None

            has_access = vstate.get("videoViewAllowed")
            access_type = vstate.get("videoAccessTypeLabel")
            if is_guest:
                msg = "Faphouse returned a guest page for this request. "
                if not has_request_cookies:
                    msg += "yt-dlp had no cookies for the video URL before loading it. "
                msg += (
                    f"Sign in at {self._LOGIN_URL} in a regular Brave window, "
                    "then retry with cookies from that profile."
                )
            elif has_access is False:
                msg = (
                    "This Faphouse account does not appear to have access to the full video"
                    f"{f' ({access_type})' if access_type else ''}."
                )
            else:
                msg = (
                    "Faphouse listed a stream, but it yielded no playable formats."
                    if m3u8 else "Could not find a playable stream in the Faphouse page."
                )
            self.raise_no_formats(msg, expected=True, video_id=video_id)

        return {
            "id": video_id,
            "title": title,
            "channel": channel,
            "uploader": channel,
            "description": description,
            "thumbnail": thumbnail,
            "duration": duration,
            "upload_date": upload_date,
            "cast": cast if cast else None,
            "tags": tags if tags else None,
            "chapters": self._extract_chapters(vstate, duration),
            # Non-standard, but VR players and file naming depend on knowing the
            # projection; passed through to --print/--parse-metadata/info.json.
            "vr_format": vr_format,
            "vr_quality": self._player_attr(webpage, "vr-quality"),
            "formats": formats,
            "subtitles": subtitles,
        }


class FaphouseModelIE(InfoExtractor):
    IE_NAME = "faphouse-model"
    _VALID_URL = r'''(?x)
         https?://(?:www\.)?''' + FaphouseIE._HOST_RE + r'''/
         (?:[a-z]{2}(?:-[a-z]{2})?/)?   # optional locale prefix
         (?:models|creators?|pornstars)/
         (?P<id>[^/?#&]+)
    '''

    # Accept:
    #  - /videos/ABC123
    #  - /videos/some-slug-ABC123
    _VIDEO_PATH_RE = re.compile(r'^/videos/(?:[A-Za-z0-9]{6}|.+-[A-Za-z0-9]{6})$')

    _HEADERS = FaphouseIE._HEADERS

    def _headers(self, url):
        return {
            **self._HEADERS,
            "Referer": url,
        }

    def _download_webpage_fallback(self, url, page_id):
        try:
            return self._download_webpage(
                url, page_id,
                headers=self._headers(url),
            )
        except ExtractorError as e:
            cause = getattr(e, "cause", None)
            FaphouseIE._raise_if_country_blocked(self, cause)
            if not (cause and "404" in str(cause)):
                raise

        url_www = re.sub(r'^https?://(?:www\.)?', 'https://www.', url)
        return self._download_webpage(
            url_www, page_id,
            headers=self._headers(url_www),
        )

    def _real_extract(self, url):
        model_id = self._match_id(url)
        webpage = self._download_webpage_fallback(url, model_id)
        origin = self._search_regex(r'^(https?://(?:www\.)?%s)' % FaphouseIE._HOST_RE, url, 'origin')

        # Model pages embed video paths in multiple places, not only in visible anchors.
        raw_video_paths = re.findall(r'/videos/[^"\'?#&\s<>]+', webpage)
        video_paths = list(dict.fromkeys(
            p for p in raw_video_paths if self._VIDEO_PATH_RE.match(p)
        ))

        if not video_paths:
            raise ExtractorError(
                "No video links found in model/creator page HTML.",
                expected=True,
            )

        entries = [
            self.url_result(f"{origin}{p}", ie=FaphouseIE.ie_key())
            for p in video_paths
        ]

        title = self._og_search_title(webpage, default=None)
        if title:
            title = clean_html(title)

        return self.playlist_result(entries, playlist_id=model_id, playlist_title=title or model_id)
