- `vicerpf gta5 prop bridge.ydr --game <game folder> --into <path of a .zdr> -o <mod folder>` puts the shape of a static
  GTA V model in the place of a GTA VI prop. The prop keeps its own textures, collision and draw distance.
  Tried in game with an earlier build, packed without `--loose`: a footbridge and a garage door had the right shape.
  Pick a prop of about the same size that stands still. If it moves, the new shape moves too. Packed with `--loose`,
  expect the prop to be black.
