- `vicerpf catalog weapons`, `catalog items`, `catalog peds` and `vicerpf map build` work on the PS5 build (01.002.001) too. Before,
  the lists stopped with "is not in data.rpf" or "is not in packs.rpf", and the map had no entities. Thanks to lupettohf for both
  fixes (#29, #30).
- `vicerpf map build` keeps the model of every entity. Five of the Xbox build's 2,628,003 had lost theirs, because the model's hash is
  also a word in the game's executable. Run it once more to get them (#30).
