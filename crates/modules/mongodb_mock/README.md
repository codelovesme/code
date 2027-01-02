# `mongodb_mock` — `mongodb` without a server

A drop-in for [`mongodb`](../mongodb/README.md): the same nine particles and
the same result shapes, over in-memory collections that live for the
process.

The additional `ReplaceOne`, `DeleteOne`, `DeleteMany`, and `EnsureIndex`
particles mirror the real module. `EnsureIndex` validates its fields but has no
storage effect; expiry is tested against real MongoDB.

```code
link "mongodb_mock" as db

send Config { url = "mock", database = "app" } to db get c

send Store { key = "settings", value = { theme = "dark" } } to db
send Fetch { key = "settings" } to db get f
assert f.value = { theme = "dark" }

send Insert { collection = "events", doc = { kind = "signup" } } to db
send Find { collection = "events", filter = { kind = "signup" } } to db get r
| r.items is an array of objects
```

## What `Find` supports

**Exact match** on any field in `filter`, or one of the comparisons `$eq`,
`$gt`, `$gte`, `$in`, `$lt`, `$lte`, `$ne` and `$nin`; `sort` by one key
(`{ field = 1 }` / `{ field = -1 }`), `limit`, `skip`. Another operator is an
`Exception`, so that a test does not pass on a filter the server would read
differently. No aggregation pipeline.

Values keep their shape and field order on the round trip, and a document
without `_id` gets one (`mock<hex>`), matching `mongodb`.

## Build

```sh
cargo build --release        # -> target/release/libmongodb_mock.so
```
