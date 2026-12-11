# 05 — UI and interaction specification

## 1. Experience target

The application should feel like a small first-party Windows utility: familiar, quiet, responsive and easy to understand.

Visual references are Windows 11 Settings, Task Manager and PowerToys, but do not copy their complexity. The app should remain substantially simpler than Task Manager.

## 2. Main window

### Overview page

Primary content, in this order:

1. Product name and small app icon.
2. Physical-memory summary: total, in use, available.
3. A simple horizontal memory composition bar.
4. Small secondary figures: standby/cache and commit, only when accurate.
5. One primary **Optimize memory** button.
6. Short status line: idle, monitoring, optimizing, completed, partial result, or error.
7. A compact “What will be optimized?” disclosure showing the selected profile/operations.

The main action must be obvious without making the user navigate through a dashboard.

### Navigation

Keep navigation minimal:

- Overview
- Cleanup
- Settings

Diagnostics should be under Settings > Advanced or a support/export action, not a prominent dashboard tab.

## 3. Cleanup page

- Preset selector: Conservative / Custom / Advanced.
- Individual operation toggles.
- Plain-language explanation for every operation.
- Risk label where appropriate.
- “Restore recommended settings” action.
- No jargon-only labels; native operation names can appear in an expandable technical explanation.

Do not make the user read a long warning before every normal cleanup. Reserve confirmation dialogs for high-impact actions or enabling automatic use of high-impact operations.

## 4. Settings

Keep settings compact:

- Appearance: System / Light / Dark.
- Start with Windows.
- Close to notification area.
- Show completion notifications.
- Automatic optimization: off by default.
- Threshold and cooldown if enabled.
- Process exclusions.
- Diagnostics export.
- About, licences, update channel and source repository.

No account, cloud sync, telemetry opt-in funnel, advertisements, AI assistant or unrelated tuning options.

## 5. Fluent design rules

- Use WinUI 3 native controls and system typography.
- Use Mica only where supported and appropriate; provide a solid fallback.
- Respect Windows light/dark theme and accent colour.
- Prefer subtle borders and spacing over heavy card decoration.
- Avoid gradients, glowing effects and excessive animation.
- Support keyboard navigation, focus visuals, screen readers and high contrast.
- Respect text scaling and display scaling.
- Keep the primary action visually dominant.
- Use native confirmation, menu and notification patterns.
- Do not imitate a Microsoft product logo or imply Microsoft authorship.

## 6. Tray experience

Context menu:

- Open
- Optimize (optional, if a selected profile exists)
- Settings (optional)
- Exit

Requirements:

- Tray icon accurately reflects idle/optimizing state.
- Tooltip remains concise.
- Explorer restart restores the icon.
- Icon changes never block the monitoring thread.
- User can fully exit from the tray.
- Closing to tray is optional and clearly configured.

## 7. Accessibility and comfort

Acceptance checklist:

- Every action works with keyboard only.
- Focus order follows visual order.
- Accessible names are present.
- Text remains readable at 100–200% scaling.
- High-contrast mode remains usable.
- Status is not communicated by colour alone.
- Motion is restrained and respects reduced-motion/system preferences where possible.
- No modal dialog for routine success; use an inline status/toast.

## 8. UI state model

Use explicit states:

`Idle → Preparing → Running(operation) → Completed | PartiallyCompleted | Failed | Cancelling → Idle`

The UI must never infer state from whether a button is enabled or whether a timer is active. Bind to an explicit application state model.

Progress should be truthful. If an operation cannot report percentage progress, show an indeterminate progress indicator and the current operation name.
