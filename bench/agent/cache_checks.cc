// Link against the candidate cache and C bindings, without a test framework.
#include "leveldb/c.h"
#include "leveldb/cache.h"

#include <cassert>
#include <memory>
#include <string>
#include <type_traits>
#include <vector>

using leveldb::Cache;
using leveldb::NewLRUCache;
using leveldb::Slice;
using Counter = size_t (*)(leveldb_cache_t*);
static_assert(std::is_same_v<decltype(&leveldb_cache_entry_count), Counter>);
static_assert(std::is_same_v<decltype(&leveldb_cache_pinned_charge), Counter>);

int main() {
  auto* cc = leveldb_cache_create_lru(256);
  assert(leveldb_cache_entry_count(cc) == 0);
  assert(leveldb_cache_pinned_charge(cc) == 0);
  leveldb_cache_destroy(cc);

  std::unique_ptr<Cache> cache(NewLRUCache(16000));
  auto add = [&](const std::string& key, size_t charge) {
    return cache->Insert(key, nullptr, charge, [](const Slice&, void*) {});
  };
  auto check = [&](size_t n, size_t pinned, size_t total) {
    assert(cache->EntryCount() == n);
    assert(cache->PinnedCharge() == pinned);
    assert(cache->TotalCharge() == total);
  };
  check(0, 0, 0);
  auto first = add("x", 5);
  auto second = cache->Lookup("x");
  check(1, 5, 5);
  cache->Release(first);
  check(1, 5, 5);

  // The old handle remains usable but no longer counts as a mapping.
  auto replacement = add("x", 7);
  check(1, 7, 7);
  cache->Release(second);
  check(1, 7, 7);
  cache->Release(replacement);
  check(1, 0, 7);
  auto held = cache->Lookup("x");
  check(1, 7, 7);
  cache->Erase("x");
  check(0, 0, 0);
  cache->Release(held);

  auto zero = add("z", 0);
  check(1, 0, 0);
  cache->Release(zero);
  std::vector<Cache::Handle*> handles;
  for (int i = 0; i < 100; i++) handles.push_back(add(std::to_string(i), 2));
  check(101, 200, 200);
  cache->Prune();
  check(100, 200, 200);
  for (auto h : handles) cache->Release(h);
  check(100, 0, 200);
  cache->SetCapacity(0);
  check(0, 0, 0);
  auto uncached = add("a", 9);
  check(0, 0, 0);
  cache->Release(uncached);

  cache->SetCapacity(16);
  cache->Release(add("p", 1));
  auto large = add("p", 2);
  check(1, 2, 2);
  cache->Release(large);
  cache->Prune();
  check(0, 0, 0);
}
