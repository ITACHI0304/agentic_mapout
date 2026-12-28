// Standalone behavioral checks for the RocksDB slice task.
#include "rocksdb/slice.h"
#include <cassert>
#include <string>
using namespace ROCKSDB_NAMESPACE;

template <typename T> void check(T& s) {
  std::string token("unchanged");
  assert(!s.ConsumePrefix("bad") && !s.ConsumeSuffix("bad"));
  assert(!s.ConsumeUntil("", &token) && !s.ConsumeUntil("x", &token));
  assert(!s.ConsumeUntil("a", nullptr));
  assert(token == "unchanged");
  assert(s.ConsumePrefix("") && s.ConsumeSuffix(""));
  assert(s.ConsumePrefix("p") && s.ConsumeSuffix("z"));
  Slice delim(s.data() + 3, 2);
  assert(s.ConsumeUntil(delim, &token));
  assert(token == std::string("b\0", 2));
  assert(s.ToStringView() == "ac");
  assert(s.ConsumeUntil("ac", &token) && token.empty() && s.empty());
}

int main() {
  const std::string input("pb\0aaacz", 8);
  Slice view(input);
  check(view);
  PinnableSlice own;
  own.PinSelf(input);
  check(own);
  assert(own.GetSelf()->empty());
  std::string external = input;
  PinnableSlice buf(&external);
  buf.PinSelf();
  assert(!buf.ConsumeUntil("a", &external) && external == input);
  check(buf);
  assert(external.empty());
  int releases = 0;
  {
    PinnableSlice pinned;
    pinned.PinSlice(input, [](void* p, void*) { ++*static_cast<int*>(p); },
                    &releases, nullptr);
    check(pinned);
    assert(pinned.IsPinned() && releases == 0);
    assert(input == std::string("pb\0aaacz", 8));
    pinned.Reset();
    assert(releases == 1);
  }
  assert(releases == 1);
}
