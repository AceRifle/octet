---
name: frontend-design
description: Design or restyle user interfaces so they look deliberate, with clear hierarchy, spacing, type, colour, states and accessibility; use when building or changing any screen or component.
---

# Frontend design

A generic interface is one where every choice was a default. Make each choice on purpose, and make it fit what is already there.

## 1. Look first

Before writing any markup or styles, look at the existing design: the colour and spacing variables, the fonts, the shared components, and two or three finished screens. Reuse them. Add something new only when nothing existing fits, and say that you did.

If there is no existing design, decide on a small system before building and state it: one typeface (two at most), four or five type sizes, a spacing scale built on one base unit, one accent colour plus neutrals, one corner radius.

## 2. Build with these checks

- **Hierarchy** — each screen has one most important thing, and it is obvious which. Show importance through size, weight and position before colour. One primary button per view.
- **Spacing** — use only values from the scale. Related things sit close together, unrelated things further apart. Align to a common edge.
- **Type** — body text at a comfortable reading size with generous line height and lines that are not too long. Few sizes and weights, used consistently.
- **Colour** — neutrals do most of the work; the accent marks actions and the current selection. Never use colour as the only signal. Support both light and dark themes if the product has them.
- **States** — design every state, not just the filled, happy one: hover, keyboard focus, pressed, disabled, loading, empty, error, success, and very long or missing content.
- **Responsiveness** — check at a narrow phone width, a medium width and a wide one. Nothing overflows or needs sideways scrolling, and touch targets are large enough for a finger.
- **Accessibility** — use the correct elements for buttons, links, headings and form fields. Everything works with the keyboard and shows a visible focus mark. Text has enough contrast. Images and icon-only buttons have text alternatives.
- **Restraint** — leave out decoration that carries no meaning.

## 3. Check it rendered

Open the result and look at it, at more than one width and in each theme. Step through it with the keyboard. If you cannot view it, say so.

## Stop conditions

Ask before changing the established look of an existing product, replacing shared components, or adding a design or icon library.

## Finished when

The interface is consistent with the existing design, all states are handled, and you have looked at it rendered. Report what you changed, the design decisions you made, anything new you added to the design system, and what you could not view.
