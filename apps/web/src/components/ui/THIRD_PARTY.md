Agent UI vendor sources are adapted with app-relative imports, local tokens, and the accessibility and workflow requirements of this repository.

| Vendored file | Upstream path | License |
|---|---|---|
| `components/ai-elements/conversation.tsx` | `packages/elements/src/conversation.tsx` | Apache-2.0 |
| `components/ai-elements/message.tsx` | `packages/elements/src/message.tsx` | Apache-2.0 |
| `components/ai-elements/tool.tsx` | `packages/elements/src/tool.tsx` | Apache-2.0 |
| `components/ai-elements/task.tsx` | `packages/elements/src/task.tsx` | Apache-2.0 |
| `components/ai-elements/suggestion.tsx` | `packages/elements/src/suggestion.tsx` | Apache-2.0 |
| `components/ai-elements/shimmer.tsx` | `packages/elements/src/shimmer.tsx` | Apache-2.0 |
| `components/ai-elements/artifact.tsx` | `packages/elements/src/artifact.tsx` | Apache-2.0 |
| `components/ai-elements/chain-of-thought.tsx` | `packages/elements/src/chain-of-thought.tsx` | Apache-2.0 |
| `components/ai-elements/reasoning.tsx` | Adapted from `packages/elements/src/reasoning.tsx` | Apache-2.0 |
| `components/ui/shadcn/button.tsx` | `packages/shadcn-ui/components/ui/button.tsx` | MIT |
| `components/ui/shadcn/badge.tsx` | `packages/shadcn-ui/components/ui/badge.tsx` | MIT |
| `components/ui/shadcn/collapsible.tsx` | `packages/shadcn-ui/components/ui/collapsible.tsx` | MIT |
| `components/ui/shadcn/tabs.tsx` | `packages/shadcn-ui/components/ui/tabs.tsx` | MIT |
| `components/ui/shadcn/scroll-area.tsx` | `packages/shadcn-ui/components/ui/scroll-area.tsx` | MIT |
| `components/ui/shadcn/popover.tsx` | `packages/shadcn-ui/components/ui/popover.tsx` | MIT |
| `components/ui/shadcn/command.tsx` | `packages/shadcn-ui/components/ui/command.tsx` | MIT |

| Retained component/dependency | Source | License / terms |
|---|---|---|
| `FileUpload` | `components/ui/file-upload.tsx`; https://ui.aceternity.com/registry/file-upload.json | Aceternity UI free component; no SPDX license supplied in registry |
| `NumberTicker` | https://magicui.design/r/number-ticker.json | MIT, Magic UI |
| `ShimmerButton` | https://magicui.design/r/shimmer-button.json | MIT, Magic UI |
| `react-dropzone` | https://github.com/react-dropzone/react-dropzone | MIT; pinned to 14.3.8 |

`FileUpload` supports the Agent import card. Dialog/CommandDialog, Tooltip, AI SDK types, Streamdown code/math/mermaid plugins, and unused Magic UI / React Bits components are not included.
