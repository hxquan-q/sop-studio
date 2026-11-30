The component implementations are based on the upstream registry payloads at the URLs below. Adaptations include app-relative imports, Motion's `motion/react` entry point, Lucide icons, brand-token colors, reduced-motion handling, accessibility improvements, and the integration required by Agent cards.

| Component | Source | License / terms |
|---|---|---|
| BlurFade | https://magicui.design/r/blur-fade.json | MIT, Magic UI |
| AnimatedList | https://magicui.design/r/animated-list.json | MIT, Magic UI |
| AnimatedShinyText | https://magicui.design/r/animated-shiny-text.json | MIT, Magic UI |
| BorderBeam | https://magicui.design/r/border-beam.json | MIT, Magic UI |
| NumberTicker | https://magicui.design/r/number-ticker.json | MIT, Magic UI |
| ShimmerButton | https://magicui.design/r/shimmer-button.json | MIT, Magic UI |
| AnimatedCircularProgressBar | https://magicui.design/r/animated-circular-progress-bar.json | MIT, Magic UI |
| DotPattern | https://magicui.design/r/dot-pattern.json | MIT, Magic UI |
| FileUpload | https://ui.aceternity.com/registry/file-upload.json | Aceternity UI free component; no SPDX license supplied in registry |
| SpotlightCard | https://reactbits.dev/r/SpotlightCard-TS-TW.json | MIT + Commons Clause, React Bits |
| ShinyText | https://reactbits.dev/r/ShinyText-TS-TW.json | MIT + Commons Clause, React Bits |
| `react-dropzone` dependency | https://github.com/react-dropzone/react-dropzone | MIT; pinned to 14.3.8 |

`FileUpload` uses the upstream Aceternity component structure with `react-dropzone`, replaces Tabler's upload icon with Lucide, accepts multiple files, and supports controlled files plus the Agent import-card prompt. The Aceternity registry response did not include SPDX license metadata; its component is identified as a free Aceternity UI component. React Bits components retain their upstream interaction logic while using the app's `--sop-*` palette and Motion's reduced-motion preference.
