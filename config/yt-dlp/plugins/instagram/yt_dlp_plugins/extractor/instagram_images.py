import re

from yt_dlp.extractor.instagram import InstagramIE, InstagramStoryIE
from yt_dlp.postprocessor.common import PostProcessor
from yt_dlp.utils import determine_ext, int_or_none, traverse_obj, url_or_none

# Upstream only knows video: a photo, or a photo slide in a carousel, comes
# back with no formats and dies as "No video formats found!". Offer the
# largest still as the one format instead, so the item downloads as an image.
# Slides that do have video are untouched.

_IMAGE_FORMAT_ID = 'image'


class _MarkImagePP(PostProcessor):
    """Flag the chosen still as an image once format selection is over.

    yt-dlp calls a format an image when vcodec and acodec are both 'none', and
    its ffmpeg postprocessors (remux, metadata, subtitles, ...) skip those.
    But format selection skips them too: nothing short of `-f image` would
    pick one. So the format is listed without codecs, which `best` accepts,
    and marked here, before download. Without this the config's
    `--remux-video mkv` wraps every photo in an mkv.
    """

    def run(self, info):
        if info.get('format_id') == _IMAGE_FORMAT_ID:
            info['vcodec'] = info['acodec'] = 'none'
        return [], info


def _image_ext(url):
    # The CDN transcodes on the way out and says so in `stp=dst-jpg_…`; the
    # path keeps the upload's name (a .png that is served as JPEG).
    served = re.search(r'[?&]stp=(?:[^&]*_)?dst-(jpg|jpeg|png|webp|heic)', url)
    return served.group(1) if served else determine_ext(url, 'jpg')


# A plain function rather than a mixin: with plugin_name= the class being
# overridden has to be the first base.
def _with_image_fallback(base):
    def _extract_product_media(self, product_media):
        info = base._extract_product_media(self, product_media)
        if info.get('formats'):
            return info

        images = traverse_obj(product_media, (
            'image_versions2', 'candidates', lambda _, v: url_or_none(v['url']), {
                'url': 'url',
                'width': ('width', {int_or_none}),
                'height': ('height', {int_or_none}),
            }))
        if not images:
            return info

        ydl = self._downloader
        if ydl and not getattr(ydl, '_instagram_image_pp', False):
            ydl.add_post_processor(_MarkImagePP(ydl), when='before_dl')
            ydl._instagram_image_pp = True

        best = max(images, key=lambda i: (i.get('width') or 0) * (i.get('height') or 0))
        info['formats'] = [{
            **best,
            'format_id': _IMAGE_FORMAT_ID,
            'ext': _image_ext(best['url']),
        }]
        return info

    return _extract_product_media


class InstagramImagesIE(InstagramIE, plugin_name='images'):
    _extract_product_media = _with_image_fallback(InstagramIE)


class InstagramStoryImagesIE(InstagramStoryIE, plugin_name='images'):
    _extract_product_media = _with_image_fallback(InstagramStoryIE)
