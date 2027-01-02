- A patch that adds to a sorted PSO map puts each item at its key's place, also when the items hold arrays of their own and
  when the same patch removes or replaces items. All key types are read: 64-bit hashes, enums and repeated keys too. When the
  file can't take an item there, it goes last and a `note:` says so. The sorted places are from NicolaiVdS (#11).
- A key the map already has is refused. Items after an added one move one place on, so a later path like `Item[5]` can find
  another item: pick it by its key, or give a `set` its `expect`.
