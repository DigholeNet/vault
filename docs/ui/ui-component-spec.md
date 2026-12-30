# Vault UI Component and Visual Acceptance Specification

This specification covers Status, Configure, Diagnostics, Runtime Logs, and About on Android, iOS, and macOS. The clients share an information hierarchy, status messages, action meanings, and icon shapes. Navigation, input, windows, and system feedback follow each platform’s conventions.

Open the [interactive prototype](index.html) locally to compare platforms, states and themes. On macOS, select **Minimum size** to review the profile editor at 680 × 520 pt or diagnostics and logs at 960 × 720 pt. Use the [color palette](#color-palette) to check both appearances.

| Screen | Android | iOS | macOS |
| --- | --- | --- | --- |
| Disconnected | [Status](index.html#Android/connect/1) | [Status](index.html#iOS/connect/1) | [Menu bar](index.html#macOS/connect/1) |
| Connected | [Status](index.html#Android/status/0) | [Status](index.html#iOS/status/0) | [Menu bar](index.html#macOS/status/0) |
| Disconnect failed | [Status](index.html#Android/status/3) | [Status](index.html#iOS/status/3) | [Menu bar](index.html#macOS/status/3) |
| Profiles | [Configure](index.html#Android/profiles/0) | [Configure](index.html#iOS/profiles/0) | [Profiles](index.html#macOS/edit/0) |
| Switch Profile | [Status](index.html#Android/status/9) · [Configure](index.html#Android/profiles/3) | [Status](index.html#iOS/status/9) · [Configure](index.html#iOS/profiles/3) | [Menu bar](index.html#macOS/status/9) |
| Profile details | [Profile Details](index.html#Android/edit/0) | [Profile Details](index.html#iOS/edit/0) | [Profiles](index.html#macOS/edit/0) |
| Diagnostics | [Connection Checks](index.html#Android/diag/4) | [Connection Checks](index.html#iOS/diag/4) | [Connection Checks](index.html#macOS/diag/4) |
| Logs | [Runtime Logs](index.html#Android/logs/1) | [Runtime Logs](index.html#iOS/logs/1) | [Runtime Logs](index.html#macOS/logs/1) |
| About | [About](index.html#Android/about/0) | [About](index.html#iOS/about/0) | [About](index.html#macOS/about/0) |

For macOS settings, see [General](index.html#macOS/general/0) and [Status](index.html#macOS/addresses/0).

Version and build numbers, IP addresses, traffic counters and diagnostic results
in the design previews are examples. Use the installed app for actual values.

## Version 0.2.1

### macOS typography and spacing

Use SwiftUI text styles. At the default system size, window content headings and diagnostic results use semibold Title 2 (17 pt). Use Body (13 pt) for navigation, actions and form values, Headline (13 pt) for groups, Callout (12 pt) for supporting text and monospaced values, and Subheadline (11 pt) for secondary annotations. The About wordmark uses Title (22 pt).

Keep sidebar rows and custom controls at least 32 pt high. Allow at least 34 pt for check rows and 36 pt for grouped form rows. Use regular native controls in forms. Let rows grow for longer translations. Compare the mockups using Actual size at 100% browser zoom.

### Search and profile controls

Use a leading magnifying glass and a trailing clear-search button when a query is present. Clearing the query preserves the source filter. Use the editable field outline at rest and a 2-unit accent outline on focus. Minimum search heights are 48dp on Android, 44pt on iOS and 32pt on macOS. Show “Copy results” and explain the copy scope for either a query or a source filter. “Clear all” always confirms deletion of all logs. Distinguish an empty log from no matches.

On mobile, place a small disclosure chevron beside the editable profile name. Keep selection separate. Align the password field with adjacent inputs and preserve the full action area for the visibility button.

### Appearance

Use the 0.2.1 state viewer for the current layouts. Keep titles and descriptions on neutral surfaces. Limit amber to warning icons and log markers. Use rose for failure icons, inline error text and destructive labels. Tint only failed check rows. Keep cancelled and unmeasured states neutral.

Show the diagnostic scope and conclusion before the action. Collapse saved targets into one row. Edit a separate draft and identify the targets used by the last run. Expand the first failed check on completion, keep stage order and separate informational Ping from required checks. On macOS align the action to the right when space permits. Log search only affects displayed and copied entries. Clearing still requires explicit confirmation for all logs.

When route verification fails or is unavailable, show the tunnel route first in the details. Keep it separate from the four connectivity checks. Identify the affected domain in the HTTPS timeout summary so it remains visible on short screens.

In compact mobile previews, show live traffic above the address list. Keep the entire device ID visible and allow a line break at its midpoint. Size the macOS popover to its contents, including the bottom shortcuts.

## Design review

- The original mobile concept used 10-unit navigation labels, field labels as small as 8.5 units, and 36-unit inputs. The revised concept uses platform navigation sizes and 12-unit field labels, shows 52-unit configuration inputs, and hides the bottom navigation in the editor to give the form more room.
- On a white surface, the original `#8A96A8` label gray had a contrast ratio of approximately 3.00:1. The original `#64748B` secondary text had a ratio of approximately 4.45:1 on the page background. The revised concept uses `#53627A` for functional secondary text on light surfaces and strengthens field outlines.
- Regular and failure screens now share server, navigation, and brand assets. Diagnostic icons retain the same outline when a row expands. Traffic direction uses arrows and labels, while failure and permission states use distinct semantic colors.
- The configuration feedback section has enough height to show its full card outlines and bottom spacing.
- Neutral surfaces and dividers use fewer colors. Indigo marks primary actions, selection, links, and progress. A solid navy card identifies an active connection. Rose marks failures, and amber marks permissions and warnings.
- The original Android navigation used a 66dp container and 10sp labels, which could clip with larger text. Apple configuration and diagnostic screens also mixed filled and outline icons. The sections below define the component behavior and visual acceptance criteria.

## Dimensions and typography

The values below are baselines at the default system text size. Android uses dp for layout and sp for text. Apple platforms use pt, and iOS text scales with Dynamic Type. Measure available width inside the system bars and display cutouts. Allow controls to grow for text, guidance, and errors.

| Component | Android | iOS | macOS |
| --- | --- | --- | --- |
| Minimum action area | 48 × 48dp | 44 × 44pt | 32 × 32pt for custom controls. Use standard sizes for native controls. |
| Typography | Page title 25–26sp (24sp on compact Status), editor title 17sp, card title 15sp, body 13sp, actions 12–14sp, labels and technical details 11.5sp, navigation 10.5sp | Page title 28pt, card title 16pt, body 17pt, actions 15pt, labels and technical details 12–13pt | Content title 17pt, group title 13pt, body and actions 13pt, technical details 12pt |
| Pages and cards | 16dp page inset below 390dp, 20dp at 390dp and above, 16dp group spacing and card padding, 20dp radius. Compact Status uses the dimensions below. | 20pt page inset, 16pt at widths of 360pt or less, 16pt group spacing and card padding, 20pt radius | 20pt window content inset, 16pt popover inset, 12–16pt group spacing and card padding, 14pt radius |
| Buttons and fields | Buttons at least 48dp high and inputs at least 52dp high | Buttons at least 44pt high and inputs at least 48pt high | Custom buttons and fields at least 32pt high, with 36pt recommended for form rows |
| Navigation and switching | Four bottom destinations with 10.5sp labels and 24dp icons. Each target is at least 52dp high. Use 6dp above and below the bar, plus the system bottom inset. Use 6dp of top and bottom padding inside each destination. Leave 2dp between the active indicator and the label. The bar grows with its labels. Diagnostic segments are at least 48dp high. | Native `TabView` and `NavigationStack`. Diagnostic segments have a minimum 44pt action area. System navigation uses system text sizes. | A 340pt menu bar popover. Settings and Diagnostics use native windows, with sidebar rows at least 32pt high. |
| Connection card | Below 390dp, use a 20dp radius and a 64dp button with a 32dp icon. At 390dp and above, use a 24dp radius and a 76dp button with a 38dp icon. | 24pt radius, 76pt power button, 38pt icon | 20pt popover card radius, 64pt power button, 32pt icon |

Icons may be smaller than their action areas. Make the full row interactive for profile selectors, expandable diagnostics, and toggles. Size secondary icons according to the table. Use system fonts for body and status text, with system font fallback for languages such as Chinese and Japanese. Use tabular numerals for durations and traffic metrics, and the system monospaced font for addresses and logs. On macOS, use the system control font and verify the minimum window sizes and display scaling.

### Connected status on iOS and Android

Follow the iOS order at every width. Place **Network details** immediately below the connection card, followed by **Live traffic**. Omit the network card when no addresses are available. Use a globe for WAN, server icons for IPv4 and IPv6, and up and down arrows for Uplink and Downlink. Keep WAN inline. At 360pt or 360dp and below, stack the tunnel address labels and values and place Downlink below Uplink. Preserve the card order when scrolling or increasing text size.

### Android Status below 390dp

Use 16dp page insets and a 16dp gap before the profile selector (minimum height 50dp). Leave 12dp between cards. The connection card has 16dp padding and a minimum height of 200dp. Allow at least 110dp for the combined icon and action. Use 18sp for the status, 13sp for the action and 22sp for elapsed time. Network and traffic cards use 18dp corners, 14dp horizontal padding and 12dp vertical padding. Keep heights flexible for larger text.

### Narrow layouts, larger text, and safe areas

- **Android** uses Views and Material 3. Let rows, bottom navigation, and form containers measure their content and enforce a minimum height. Use sp for text and dp for spacing and action areas. Allow enough vertical room for fallback fonts. On Android 14 and later, test nonlinear scaling at the largest system font size. Coordinate the system bars, cutouts, and keyboard insets through a single `WindowInsetsCompat` layer. Use system Back in the editor. When the keyboard opens, hide the bottom navigation and scroll the active field and its error into view. Restore navigation and scroll position as appropriate when the keyboard closes. [Android touch targets](https://developer.android.com/guide/topics/ui/accessibility/apps) · [Android font scaling](https://developer.android.com/about/versions/14/features#non-linear-font-scaling) · [Android window insets](https://developer.android.com/develop/ui/views/layout/edge-to-edge)
- **iOS** uses `TabView`, `NavigationStack`, and system safe areas. Profile Details uses the native Back control and a toolbar Save action, with the tab bar hidden. Use system text styles or `@ScaledMetric` for custom sizes. Prefer vertical layouts at accessibility text sizes. Keep the active field, its error, and Save reachable when the keyboard appears. [Apple layout guidance](https://developer.apple.com/design/human-interface-guidelines/layout)
- **macOS** keeps connection status, actions, and shortcuts in the menu bar popover. Settings, diagnostics, and logs use native windows. Settings opens with an 800 × 620pt content area, a 150pt sidebar, and the native title bar. The macOS mockups use the default window frames of 800 × 652pt for Settings and 960 × 752pt for Diagnostics and Runtime Logs. The menu bar mockups use a 340pt width and reflect the measured height for the sample content. Make all actions reachable by keyboard, preserve a visible focus ring, and use Escape to dismiss or cancel where applicable. Provide system scrolling for shorter windows. Test Settings at its 680 × 520pt minimum frame and Diagnostics at its 960 × 720pt minimum frame. [Apple accessibility guidance](https://developer.apple.com/design/human-interface-guidelines/accessibility)
- **Reflow** at widths of 360dp or 360pt or less, at accessibility text sizes, or when content cannot fit on one line. Stack the profile name and action hint, address labels and values, and Uplink and Downlink metrics. Let technical values wrap and preserve the original value when copied. Allow two lines for navigation labels where needed. If the complete label still cannot fit, use a meaningful localized short label and retain the full accessible name. Forms, guidance, and results can scroll vertically. Logs may scroll within their own region.

## Icons and semantic colors

Use monochrome outline icons for actions. Shared custom icons use a 24 × 24 view box, a 1.8-unit stroke, and rounded caps. Standard action icons are 24dp or 24pt on mobile and 18–20pt on macOS. Field accessories and supporting icons may use 16–20 units while retaining the action areas specified above. Android uses VectorDrawable assets. Apple platforms use equivalent regular outline SF Symbols or the shared vector when the shape differs substantially. Keep the icon shape consistent across selection states and indicate selection through color, a tinted surface, and accessibility semantics. The app mark, system controls, and small status dots follow their own conventions.

Diagnostic and selected-profile status markers use a single outline circle with a transparent interior. The circle and its symbol share one foreground color. Tinted surfaces indicate the selected state of navigation controls.

| Use | Icons | Color and state |
| --- | --- | --- |
| Primary navigation | Bars for Status, sliders for Configure, a waveform for Diagnostics, an information circle for About | Secondary content color when unselected. Indigo and a pale indigo surface when selected. |
| Connection and recovery | Power, circular retry arrow, shield or lock for permissions, progress indicator while working | Indigo for connect and retry, rose for failure, amber for VPN permissions. |
| Lists and forms | Server rack, back and disclosure arrows, eye and crossed-out eye | Secondary content color for accessories and indigo for key actions. Rotate the same disclosure glyph for expanded rows. |
| Diagnostics | Checkmark for passed, exclamation mark for failed, dash for skipped | Indigo for passed, rose for failed, and secondary content color for skipped. An incomplete result uses a monochrome amber warning icon. The outline and exclamation mark use the same foreground color. |
| Addresses, traffic, and logs | Globe or server rack, up and down arrows, overlapping documents for copy, trash can for clear | Secondary content color for traffic arrows and the primary text color for rates. Use secondary content color or indigo for copy, and rose for delete and clear. |

### Color palette

| Role | Light | Dark |
| --- | --- | --- |
| Page background / card | `#F4F6FA` / `#FFFFFF` | `#101625` / `#1D263A` |
| Primary / secondary text | `#151F37` / `#53627A` | `#F1F5F9` / `#BBC6DD` |
| Primary action / label | `#514BC8` / `#FFFFFF` | `#514BC8` / `#FFFFFF` |
| Links and icons | `#4842BF` | `#BCBFFF` |
| Neutral surface / selected surface | `#E8EDF5` / `#EEEFFB` | `#28334A` / `#313657` |
| Connected card | `#182654` | `#222F56` |
| Connected card primary / secondary text | `#F1F5F9` / `#D7DFEF` | `#F1F5F9` / `#D7DFEF` |
| Failure and destructive foreground / failure surface | `#A73551` / `#FCF2F5` | `#F3A7B7` / `#392B3C` |
| Permission foreground | `#89591F` | `#EAC087` |
| Diagnostic warning foreground / surface | `#89591F` / `#FAF3E8` | `#EAC087` / `#3B3531` |
| Field background / editable field outline | `#F8FAFD` / `#748199` | `#151E30` / `#838FA9` |
| Decorative divider | `#DFE5EF` | `#35425A` |
| Disabled or decorative elements | `#8A96A8` | `#8A96A8` |

Apply the dark colors by role and keep spacing, hierarchy, and action areas unchanged. Use **Dark** in the prototype to compare appearances. Use secondary text for hints. Reserve the permission color for the shield on neutral surfaces. Check both appearances in the running clients.

Body text, functional labels, and errors must reach 4.5:1 against their actual background. Icons needed to identify actions, editable field outlines, and focus rings must reach 3:1. Express status through text and an icon. Combine decorative graphics with their parent control for accessibility, and give icon-only buttons an action name and the applicable selected or expanded state. [WCAG text contrast](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html) · [WCAG non-text contrast](https://www.w3.org/WAI/WCAG22/Understanding/non-text-contrast.html)

## Component states and interactions

| Component | Behavior |
| --- | --- |
| Status badge (iOS, Android and macOS) | Keep the current state visible beside the title. Move it below the title when space is limited. Highlight Connected with an indigo dot, dark indigo text and a soft indigo background. Use neutral colors for every other state. For a quick manual stop, keep Disconnecting visible for 500ms from the tap. Show failures and new connections immediately. On iOS and macOS, a failed disconnect leaves the actual system tunnel state in the badge. |
| Connection card | Show “Add Profile” when empty and “Connect” when disconnected. Use a navy card with “Disconnect” when connected. Show a neutral surface, status text, and progress while connecting, reconnecting, or disconnecting. Prevent duplicate requests. For connection failures, show a readable reason and offer “Retry,” or “Authorize VPN” when permission is required. On mobile, the icon and action text form one control. On macOS, group the circular icon and its label into a single popover action. Give it a tooltip and an accessible name that match the current action. Show press, disabled, and keyboard focus states, and respect Reduce Motion. |
| Android disconnect failure | Show the failure with an “OK” action. Dismissing it clears the warning without reconnecting or resuming a queued profile switch. |
| iOS and macOS disconnect failure | Keep the system tunnel state in the badge. On iOS, show “Disconnect failed” above the action. In the macOS popover, show the failure message below the action. Both platforms offer “Retry Disconnect” even if the tunnel is down and settings still need cleanup. Retry only the stop operation. Disable the control while cleanup runs. |
| macOS connection feedback | Use indigo progress for connecting and reconnecting and a neutral badge while disconnecting. Keep Disconnect available during reconnection. Show elapsed time, addresses, and traffic when the tunnel is connected. Use the iOS status titles for the macOS menu bar label. |
| macOS profile switching | Center the confirmation card inside the menu bar popover. Place “Cancel” on the left and “Switch” on the right in equal-width buttons. Escape cancels the switch. |
| Mobile profile switching | When connected, choosing a different profile from Status or Configure opens a centered confirmation. Use a native alert on iOS and a Material 3 dialog on Android. Name the destination and explain that the current tunnel will disconnect. Show “Cancel” and “Switch”. Keep the current profile and tunnel until the user confirms. After a confirmed switch starts in Configure, open Status to show progress. Cancelling or selecting a profile while disconnected keeps Configure open. On iOS, keep “Use” visible but disabled on unselected rows while the connection changes. |
| Profile selection and editing | Identify the selected row with a checkmark and an accessible selected state. Let long names, lock reasons, and field errors wrap. Preserve input during saves, block duplicate submissions, and display errors below the associated field. Give the password toggle “Show password” and “Hide password” labels, and retain focus when it changes. Use system confirmation for deletion. |
| Cancelling diagnostics | Replace the run button with a secondary “Cancel checks” action during a run. A tap stops progress updates immediately. On Apple platforms, show “Checks cancelled” and restore “Run Again” while the app finishes stopping the old run in the background. On Android, briefly show “Cancelling…” if the worker is still stopping. Retain completed results from the current run and label unrun checks “Not measured.” Direct and tunnel checks use the same flow. On macOS, place the action beside the summary or below it in compact layouts. The top row contains the tab switcher. |
| Diagnostics and logs | Make the full diagnostic row expand and label outcomes as passed, failed, or skipped. Allow failure details and long domains to expand or wrap and expose the full value for copying. Logs support selection, copying, and clearing, with system confirmation before clearing. Provide text for loading, empty, result, and failure states, and announce progress or results at appropriate intervals. |
| Data and guidance | Show available network details, elapsed time, and traffic when connected. Hide unavailable addresses. Associate errors and warnings with the relevant content. Avoid announcing every update to the connection timer or live traffic. |
| About | Use the page or window background. Center the app icon, name, version and build number, one sentence of product information, the repository link showing the full address `https://github.com/DigholeNet/vault`, and copyright. Use the appropriate text and accent colors in dark mode. |

## Acceptance matrix

| Platform | Verify whenever shared components change |
| --- | --- |
| Android | Test narrow layouts at 320dp and 360dp and a typical width near 412dp. Cover default and maximum font sizes, a larger display size, gesture and three-button navigation, cutouts, landscape, and the open keyboard. Include at least one non-Pixel environment to verify font fallback and system insets. |
| iOS | Test a small iPhone around 375pt wide and an iPhone with a notch or Dynamic Island, at default and maximum accessibility text sizes. Cover the open keyboard, system Back, VoiceOver, and Reduce Motion. |
| macOS | Test the menu bar popover and both windows at typical and minimum sizes, in light and dark mode. Complete primary actions with Tab, Shift-Tab, Space or Return, and Escape. Check VoiceOver order, focus, and native popovers. |

- Cover light and dark mode, Chinese, English, and longer Spanish or Japanese labels. Use long profile names, full IPv6 addresses, long domains, and multiline errors to test reflow.
- With the same test data, check disconnected, connected, and failure states, permission cancellation, save validation errors, diagnostic expansion and cancellation, and log copying. Confirm that key text stays visible, action areas meet their minimums, system UI leaves controls unobstructed, complete values can be copied, and icons retain the same meaning across platforms.
- Include default screenshots for all three platforms when changing shared components. Add a relevant screenshot at the largest Android font size on a narrow screen, the largest iOS accessibility text size, and the smallest macOS window. Use screenshots for layout comparisons and test action areas, keyboard access, and announcements interactively.

## Implementation entry points

- The Android clients use [values](../../clients/android/app/src/main/res/values), [values-night](../../clients/android/app/src/main/res/values-night), and the [bottom navigation color selector](../../clients/android/app/src/main/res/color/bottom_nav_color.xml) for colors, type, and styles. Reuse icons from [drawable](../../clients/android/app/src/main/res/drawable). Bottom navigation and window insets are handled in [activity_main.xml](../../clients/android/app/src/main/res/layout/activity_main.xml) and [MainActivity.kt](../../clients/android/app/src/main/java/net/dighole/vault/MainActivity.kt).
- Apple dynamic colors and shared cards are defined in [VaultTheme.swift](../../clients/apple/Vault/UI/Shared/VaultTheme.swift). iOS navigation is in [IosMainView.swift](../../clients/apple/Vault/UI/iOS/IosMainView.swift). The macOS menu bar popover and windows are managed by [MacosMenuView.swift](../../clients/apple/Vault/UI/macOS/MacosMenuView.swift) and [WindowManager.swift](../../clients/apple/Vault/UI/macOS/WindowManager.swift).
