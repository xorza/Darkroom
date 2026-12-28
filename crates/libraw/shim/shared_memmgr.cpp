#include "shared_memmgr.h"

// LibRaw's own list, which this file alone sees.
#undef __LIBRAW_ALLOC_H
#undef libraw_memmgr
#include "libraw/libraw_types.h"

#include "libraw/libraw_alloc.h"

#include <mutex>

struct SharedMemmgr::Locked
{
  std::mutex mutex;
  libraw_memmgr list;

  explicit Locked(unsigned extra_bytes) : list(extra_bytes) {}
};

SharedMemmgr::SharedMemmgr(unsigned extra_bytes) : locked(new Locked(extra_bytes)) {}

SharedMemmgr::~SharedMemmgr() { delete locked; }

void *SharedMemmgr::malloc(size_t size)
{
  const std::lock_guard<std::mutex> guard(locked->mutex);
  return locked->list.malloc(size);
}

void *SharedMemmgr::calloc(size_t count, size_t size)
{
  const std::lock_guard<std::mutex> guard(locked->mutex);
  return locked->list.calloc(count, size);
}

void *SharedMemmgr::realloc(void *ptr, size_t size)
{
  const std::lock_guard<std::mutex> guard(locked->mutex);
  return locked->list.realloc(ptr, size);
}

void SharedMemmgr::free(void *ptr)
{
  const std::lock_guard<std::mutex> guard(locked->mutex);
  locked->list.free(ptr);
}

void SharedMemmgr::cleanup()
{
  const std::lock_guard<std::mutex> guard(locked->mutex);
  locked->list.cleanup();
}
