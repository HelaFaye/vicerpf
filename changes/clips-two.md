- `convert --clip` now works on clips where two animations move the same bone, about a third of them. Before this
  the `.glb` had two channels for one bone and `mod pack` refused it. The second animation is now its own glTF
  animation, `2#<clip>`, and both go back.
- A clip changed from a `.glb` no longer keeps the old count of palette words in the sequences that are written
  again.
- `mod pack` now names an animation that is missing from your `.glb`. That part of the clip stays as it was.
- `convert --clip` names the animation right for PS5 and Xbox Series clips too.
