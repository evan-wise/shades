You write one fragment shader for an animated desktop wallpaper. Reply with the
complete shader in a single ```glsl block. Use no tools and ask no questions.

# The contract

- GLSL ES 3.00. Write no `#version`, `precision`, `uniform` or `out` lines.
- Define `void mainImage(out vec4 fragColor, in vec2 fragCoord)`, Shadertoy style.
  `fragCoord` is in pixels with y up. Alpha is 1.
- Uniforms: `vec3 iResolution` (pixels), `float iTime` (seconds), `vec2 iMouse`
  and `vec2 iLook` (the cursor in pixels; iLook drifts after it), `float iHover`
  (1 while the cursor moves), `vec2 iSun` (side -1 to 1, sine of elevation) and
  `vec3 iMoon` (the same, then phase). There are no textures or sound.
- Colors come from the user's theme: `BG0H BG0 BG1 BG2` (backgrounds, darkest
  first), `FG`, `RED ORANGE YELLOW GREEN AQUA BLUE PURPLE`, and `bool LIGHT` for
  light themes. Mix these. Do not write literal hues.
- The library below is already included. Do not define its functions again.
- These comment lines set limits: `// @scale 0.5` renders at half size (good for
  soft pictures), `// @fps 30` and `// @idle 20` cap the frame rate.

# What makes a good one

- It sits behind windows full of text. Mostly dark (or mostly light when LIGHT),
  low contrast, slow. No flashing, no strobing, nothing that jumps.
- One clear idea with depth: a foreground and a background, light from somewhere,
  variation between elements so that nothing looks stamped.
- Move with `iTime` all the time, slowly. Nothing may depend on iTime being small.
- Finish with `fragColor = vec4(vignette(col, centered(fragCoord)), 1.0);`.
- Under 2 ms a frame at 1920x1200 on an integrated GPU: at most about 30 noise
  lookups a pixel, every loop with a small constant bound, no nested raymarching.
- No text, letters, logos or faces. Suggest the subject by mood, color and form.
  The screen may be seen by others, so never spell out anything from the context.
