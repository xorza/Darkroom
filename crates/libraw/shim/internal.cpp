// Accessors for LibRaw state its C API does not expose, reached through the `LibRaw` object in
// `libraw_data_t::parent_class` and its public `get_internal_data_pointer`.

// Declares the lossless-JPEG reader `libraw_lumos_tiles_readable` asks.
#define LIBRAW_LIBRARY_BUILD
#include "libraw/libraw.h"

#include <climits>
#include <cstring>
#include <ctime>

#ifdef _OPENMP
#include <omp.h>
#endif

extern "C" void libraw_lumos_set_decode_threads(int threads)
{
#ifdef _OPENMP
  omp_set_num_threads(threads);
#else
  (void)threads;
#endif
}

extern "C" unsigned libraw_lumos_openmp(void)
{
#ifdef _OPENMP
  return 1;
#else
  return 0;
#endif
}

extern "C" unsigned libraw_lumos_fuji_width(libraw_data_t *lr)
{
  LibRaw *raw = static_cast<LibRaw *>(lr->parent_class);
  return raw->is_fuji_rotated();
}

extern "C" unsigned libraw_lumos_is_floating_point(libraw_data_t *lr)
{
  LibRaw *raw = static_cast<LibRaw *>(lr->parent_class);
  return raw->is_floating_point() != 0;
}

extern "C" int libraw_lumos_fuji_lossless(libraw_data_t *lr)
{
  LibRaw *raw = static_cast<LibRaw *>(lr->parent_class);
  return raw->get_internal_data_pointer()->unpacker_data.fuji_lossless;
}

extern "C" unsigned libraw_lumos_crx_coding(libraw_data_t *lr, int *enc_type, int *image_levels)
{
  LibRaw *raw = static_cast<LibRaw *>(lr->parent_class);
  const libraw_internal_data_t *internal = raw->get_internal_data_pointer();
  int track = internal->unpacker_data.crx_track_selected;
  if (track < 0 || track >= LIBRAW_CRXTRACKS_MAXCOUNT || track >= internal->unpacker_data.crx_track_count)
    return 0;
  *enc_type = internal->unpacker_data.crx_header[track].encType;
  *image_levels = internal->unpacker_data.crx_header[track].imageLevels;
  return 1;
}

// LibRaw reads the EXIF capture time with `mktime`, as a local time of the machine decoding it;
// `localtime` in the same process gives the camera's clock back, whatever zone this machine is in,
// except a time inside that zone's spring gap, which `mktime` moved.
extern "C" unsigned libraw_lumos_camera_clock(libraw_data_t *lr, char *text, size_t capacity)
{
  time_t stamp = lr->other.timestamp;
  if (stamp <= 0)
    return 0;
  struct tm clock;
#ifdef _WIN32
  if (localtime_s(&clock, &stamp) != 0)
    return 0;
#else
  if (localtime_r(&stamp, &clock) == nullptr)
    return 0;
#endif
  return strftime(text, capacity, "%Y-%m-%dT%H:%M:%S", &clock) != 0;
}

namespace
{
// `LibRaw` keeps its lossless-JPEG reader protected, where a derived class names it.
struct Access : LibRaw
{
  static constexpr int (LibRaw::*start)(jhead *, int) = &Access::ljpeg_start;
  static constexpr void (LibRaw::*end)(jhead *) = &Access::ljpeg_end;
};

// A read of the lossless-JPEG header at the input's position; whatever it allocated goes with it,
// from a header read in part too.
struct Header
{
  LibRaw *raw;
  jhead jh;

  explicit Header(LibRaw *raw) : raw(raw), jh() {}
  Header(const Header &) = delete;
  Header &operator=(const Header &) = delete;
  ~Header() { (raw->*Access::end)(&jh); }

  // In full: a read of the frame's facts alone passes a header with no Huffman table.
  bool reads() { return (raw->*Access::start)(&jh, 0) != 0; }
};
} // namespace

// The three lossless-JPEG decoders stop at a tile whose header does not read, with no error and the
// rest of the raw buffer unwritten; every one of them walks the tiles in this order.
extern "C" int libraw_lumos_tiles_readable(libraw_data_t *lr)
{
  LibRaw *raw = static_cast<LibRaw *>(lr->parent_class);
  try
  {
    libraw_decoder_info_t decoder = {};
    if (raw->get_decoder_info(&decoder) != LIBRAW_SUCCESS || !decoder.decoder_name)
      return 1;
    const bool tiled = !strcmp(decoder.decoder_name, "lossless_dng_load_raw()") ||
                       !strcmp(decoder.decoder_name, "sony_ljpeg_load_raw()");
    if (!tiled && strcmp(decoder.decoder_name, "lossless_jpeg_load_raw()"))
      return 1;

    libraw_internal_data_t *internal = raw->get_internal_data_pointer();
    const unpacker_data_t &unpacker = internal->unpacker_data;
    LibRaw_abstract_datastream *input = internal->internal_data.input;
    if (!tiled || unpacker.tile_length >= INT_MAX)
    {
      input->seek(unpacker.data_offset, SEEK_SET);
      return Header(raw).reads();
    }
    INT64 entry = unpacker.data_offset;
    for (unsigned row = 0; row < lr->sizes.raw_height; row += unpacker.tile_length)
      for (unsigned col = 0; col < lr->sizes.raw_width; col += unpacker.tile_width, entry += 4)
      {
        uchar offset[4];
        input->seek(entry, SEEK_SET);
        if (input->read(offset, 4, 1) != 1)
          return 0;
        input->seek(libraw_sget4_static(unpacker.order, offset), SEEK_SET);
        if (!Header(raw).reads())
          return 0;
      }
    return 1;
  }
  catch (...)
  {
    return 0;
  }
}
