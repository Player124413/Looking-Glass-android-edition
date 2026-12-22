# Aim pointer

The aiming point is a world-space particle glow, using the local `fx_emitter_target` model and its original sprite material. It follows Alice's aim and stops at the nearest supported actor or solid surface, including moving doors. The glow sits at 90% of the contact distance to keep it in front of the surface; open space uses the weapon's bounded range. Rendering respects depth and fog.

The pointer keeps the original `fx_emitter_target` sprite material and its full authored per-particle opacity instead of attenuating opacity to 0.1 (the alpha-additive blend also multiplies by particle alpha, so attenuation made the mobile dot nearly transparent). Sprites draw at `0.5` scale rather than `0.2` so the aim point is solid and readable at low mobile resolutions without becoming a wide, washed-out flare. The scale choice is local to the pointer, including the red variant; other effects keep their existing appearance.

Primary weapon declarations select the marker and its range. The default is blue with a 1000-unit range. The Blunderbuss uses the red variant (reticle type 4). Weapons with reticle types 2 or 3 (Cards, Jacks and the Croquet Mallet) mark only the currently tracked enemy with two blue target emitters orbiting it, and draw no marker when no enemy is tracked. Weapons declaring reticle type 0 omit the marker. These declarations are read from the user's local assets. No assets or original script text are embedded in source.

The marker is hidden during performances, menus, free flight, death and unavailable weapon movement states. Pausing freezes its cosmetic clock. Changing weapons, hiding the marker or moving its endpoint a large distance clears the short particle trail. Its state is cosmetic and does not change saves, weapon contacts, costs, auto-aim or route/event identifiers.

This restores the endpoint indicator and target-orbit pairs for reticle types 2 and 3. The native fade after ten seconds without firing remains fidelity work. The port uses its existing player eye/aim and collision targets; the original's weapon minimum range does not allow this indicator to pass through a nearby obstruction.

`--targeting-render-check` verifies the original blue/red artwork, disabled weapon/context and depth occlusion. Unit fixtures verify nearest actor/world contacts, a target behind a wall, clear-space range, embedded starts and weapon-rule parsing. Evidence is retained under `private/aim-pointer/`.
