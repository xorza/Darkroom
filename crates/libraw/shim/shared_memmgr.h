// Included ahead of every source of the library, by the build script: LibRaw's list of what it
// allocated, `libraw_memmgr`, under a lock.
//
// LibRaw locks the list under OpenMP alone, and its decoders allocate from every thread they run on.
// Refused: `LIBRAW_NO_CR3_MEMPOOL`, which takes a CR3's buffers off the list and leaks them when its
// decode fails, and leaves the list a RAF's strips allocate from.
#pragma once

#include <stddef.h>

class SharedMemmgr
{
public:
  explicit SharedMemmgr(unsigned extra_bytes);
  ~SharedMemmgr();
  SharedMemmgr(const SharedMemmgr &) = delete;
  SharedMemmgr &operator=(const SharedMemmgr &) = delete;

  void *malloc(size_t size);
  void *calloc(size_t count, size_t size);
  void *realloc(void *ptr, size_t size);
  void free(void *ptr);
  void cleanup();

private:
  struct Locked;
  Locked *const locked;
};

// The guard of `libraw_alloc.h`, which holds the class alone, and its name. No header of LibRaw's comes
// in here: what each declares hangs on defines its sources make first.
#define __LIBRAW_ALLOC_H
#define libraw_memmgr SharedMemmgr
