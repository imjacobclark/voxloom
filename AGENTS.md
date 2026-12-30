# Voxloom repository instructions

## UI design and implementation

- Use the existing React, Tailwind and shadcn/Radix components as the design system. Reuse accessible primitives, semantic tokens and Lucide icons. Use system font fallbacks and original Voxloom visuals.
- Content leads. Make current work, the queue and actionable errors immediately visible. Group content, generation, intake and maintenance into predictable views with a clear selected state.
- Use a consistent type hierarchy, restrained semantic color, aligned spacing, nested corner radii and subtle separation. Reserve translucency for navigation chrome and use solid surfaces for reading text, logs, and forms.
- Support system light/dark appearance, visible keyboard focus, readable contrast, reduced motion and reduced transparency. Provide descriptive labels, state text alongside color, and touch-sized controls on narrow screens. Keep long titles, prompts, and tables readable without horizontal page overflow.
- Use a focused accessible dialog for pipeline inspection and explicit destructive confirmation. Preserve form input across navigation, keep status and errors visible, and offer clear loading and empty states. Verify desktop and narrow layouts and keyboard interaction.
- Build the UI with `npm run build` in `crates/voxloom-server/ui` and commit the generated `dist/ui.js` and `dist/ui.css` with source changes.

## Incorporated Apple design guidance

The following reference texts are reproduced verbatim from mjmirza/apple-design-system, revision 136dee403678ef7e82201d7e29ddfbed2efa0334, under its OpenRoots Agent License 2.3. The original project guidance above governs this web application. Native Apple-specific catalog entries are included as reference for translating the principles into web equivalents.

# Apple Design Language. Governance and how to apply it everywhere

This is the doctrine for using this catalog. It applies to Apple-platform work
(Swift, SwiftUI, UIKit) AND, for the principles only, to web and any other kind
of development.

## The legal line (read this first)

There are two different things here, and they have different rules.

1. **Apple's design principles** (clarity, deference, depth, hierarchy, harmony,
   consistency, the Liquid Glass approach). These are ideas. Ideas are not
   copyrightable. You may apply them anywhere, including on the web, using your
   own assets and fonts.

2. **Apple's design files** (the UI kits, the San Francisco and New York fonts,
   SF Symbols, templates, glyphs, bezels). These are Apple's property, licensed
   for mock-ups of user interfaces for software that runs on Apple's operating
   systems. Do not use Apple's actual font, symbol, or kit files on the web or
   in non-Apple products beyond what their licenses allow. See `CREDITS.md`.

So. Apply the thinking everywhere. Use the files only where Apple allows.

## The principles to apply

The classic three.
- **Clarity.** Legible text at every size, precise icons, clear meaning. Let
  content lead.
- **Deference.** The UI helps people understand and interact with content, and
  then gets out of the way. Restraint over decoration.
- **Depth.** Visual layers and motion convey hierarchy and give life, so people
  understand where they are.

The Liquid Glass era adds emphasis on.
- **Hierarchy.** Make the most important thing obviously the most important,
  through size, spacing, and placement, not color tricks alone.
- **Harmony.** Align to the platform's shapes, spacing, and concentric corner
  geometry so custom UI sits naturally next to system UI.
- **Consistency.** Reuse standard components and behaviors so people already know
  how to use your app.

## How to apply it on Apple platforms

1. Start from the catalog. `catalog/01-components.md` for what exists by name,
   `catalog/02-foundations.md` for color, typography, Materials, SF Symbols,
   layout, motion, and accessibility, `catalog/03-patterns.md` for flows.
2. Prefer standard components over custom ones. They get Liquid Glass, Dynamic
   Type, and accessibility for free.
3. Use the official UI kit for the target platform (see
   `catalog/10-resources-downloads.md`) as the source of truth for spec.
4. Use SF Symbols for icons, San Francisco and New York for type, system colors
   for color, and the system Materials so content stays legible.
5. Respect light and dark, Dynamic Type, Reduce Motion, and the platform's
   safe areas.

## How to apply it on the web and other platforms

1. Use the catalog as a reference for the principles and the mental model, not as
   a source of Apple's files.
2. Translate the idea, not the asset. A web app can have clear hierarchy,
   deference to content, depth through layering, and consistent reusable
   components without using Apple's fonts or symbols.
3. Use your own design language and your own assets. On the web that is the
   project's existing system (for example a chosen type pairing, color system,
   and component library), not Apple's restricted resources.
4. Glass-like translucency on the web is a visual idea you can build with your
   own CSS. It is not Apple's Liquid Glass file or asset.

## Composition with existing project rules

This doctrine sits under, and never overrides, the project's own design rules.
On the web the project's chosen design language and its UI rules govern the look.
This catalog informs the thinking and is the reference for what Apple offers by
name. It is not a license to copy Apple's look onto a non-Apple product, and not
a replacement for the project's own design language.
# Overview and the current design language

This is the entry point to the catalog. It records the current Apple platforms,
the current design language (Liquid Glass), and how the catalog is organized.

## Platform and design-resource versions (observed June 2026)

These are the versions of the official design resources published on
https://developer.apple.com/design/resources/ at the time of writing.

| Platform | Design-resource / UI Kit version | Formats offered |
|---|---|---|
| iOS | 27 | Figma, Sketch |
| iPadOS | 27 | Figma, Sketch |
| macOS | 27 | Figma, Sketch |
| watchOS | 26 | Figma, Sketch |
| tvOS | 18 (UI Kit), templates current | Sketch, Photoshop |
| visionOS | 26 (also a visionOS 2 kit) | Figma, Sketch |

All of these run on the Liquid Glass generation of Apple's operating systems.

## Liquid Glass, the current design language

Liquid Glass is the design language Apple announced on 9 June 2025 at WWDC and
shipped across iOS 26, iPadOS 26, macOS Tahoe 26, tvOS 26, watchOS 26, and
visionOS 26. It was refined for iOS 27, iPadOS 27, and macOS 27 ("Golden Gate")
at WWDC 2026.

What it is. A translucent system finish that reflects and refracts its
surroundings and shifts as content moves beneath it, used to draw focus to
content. It reaches from the smallest controls (buttons, switches, sliders, text
and media controls) to large structures (tab bars and sidebars).

What changed in behavior. Hierarchy is no longer fixed. The interface can
prioritize, simplify, or hide structures such as the tab bar based on the
content and what the person is doing. Earlier versions kept these elements
static.

What changed in iOS 27 and macOS 27 (the 2026 refinement). Apple reduced the
default transparency so content stays legible, added a slider that lets people
choose anywhere from a tinted opaque look to a clearer glass look, adjusted
sidebar corner radii on iPad and Mac, and redesigned app icons. Developers
gained APIs that tap the system transparency engine so custom icons keep
contrast at any glass setting.

What designers and developers do differently. Lead with content and a clear
hierarchy. Let spacing, size, and component behavior guide the eye rather than
relying on color or effects alone. Choose the glass treatment that highlights
content instead of hiding it. Respect adaptive light and dark behavior and the
new concentric, consistent corner shapes. Test legibility at the full range of
the opacity setting.

Sources.
- Apple Newsroom, the June 2025 software-design announcement (apple.com/newsroom)
- [Liquid Glass, Wikipedia](https://en.wikipedia.org/wiki/Liquid_Glass)
- [iOS 27 Liquid Glass changes, Macworld](https://www.macworld.com/article/3089789/big-changes-are-coming-to-ios-27-but-liquid-glass-is-here-to-stay.html)
- [iOS 27 and macOS 27 changes, Cult of Mac](https://www.cultofmac.com/news/liquid-glass-changes-ios-27-macos-27)

## How the catalog is organized

| File | What it covers |
|---|---|
| `00-overview.md` | This file. Versions and the Liquid Glass design language |
| `01-components.md` | Every UI component, by name, grouped, with when to use |
| `02-foundations.md` | Foundations (color, typography, Materials, SF Symbols, layout, motion, accessibility, and more) |
| `03-patterns.md` | Interaction patterns (onboarding, loading, modality, feedback, settings, and more) |
| `04-inputs.md` | Inputs (Digital Crown, Apple Pencil, Camera Control, gestures, Siri, and more) |
| `05-technologies.md` | Technologies and which ship a design template (App Clips, Wallet, Live Activities, Sign in with Apple, and more) |
| `06-platforms.md` | Designing for each platform, the defining traits |
| `10-resources-downloads.md` | Every downloadable resource, by name, with source links |
| `_extracted/` | Real file names and Sketch symbol names pulled from the downloaded assets |

For ownership, license, and the legal boundary, read `CREDITS.md` and `NOTICE`
at the repo root before using any asset.
# Components

Every UI component Apple documents in the Human Interface Guidelines, grouped as
the HIG groups them. Names are facts (Apple's). The "what" and "when" columns are
this project's own concise paraphrase, not Apple's prose.

Snapshot current to mid-2026 (iOS 27, iPadOS 27, macOS 27, watchOS 26, tvOS 18,
visionOS 26). Verify the latest at
https://developer.apple.com/design/human-interface-guidelines/components

Platform key. iOS, iPadOS, macOS, watchOS, tvOS, visionOS.

## Content

| Component | Platforms | What it is | When to use |
|---|---|---|---|
| Charts | iOS, iPadOS, macOS, watchOS, visionOS | Data visualization built with Swift Charts | Show trends, comparisons, and distributions in data |
| Image views | all | Displays one image or an animated sequence | Present photos, illustrations, or rendered art |
| Text views | all | Scrollable area of read-only or editable multiline text | Show or edit long-form text |
| Web views | iOS, iPadOS, macOS, visionOS | Embeds web content inside the app | Display HTML or a remote page in place |

## Layout and organization

| Component | Platforms | What it is | When to use |
|---|---|---|---|
| Boxes | macOS | A bordered region that groups related controls | Visually group settings on macOS |
| Collections | iOS, iPadOS, macOS, tvOS, visionOS | An ordered grid or group of items | Show a gallery or grid of content |
| Column views | macOS | A hierarchy shown as side-by-side columns | Browse deep hierarchies, Finder-style |
| Disclosure controls | iOS, iPadOS, macOS, visionOS | Shows or hides a section of content | Reveal or hide detail and nested items |
| Labels | all | Static text that describes UI or content | Caption controls and show short read-only text |
| Lists and tables | all | Rows of data, optionally in columns | Present settings, structured rows, and data tables |
| Lockups | tvOS | A combined image and text focusable unit | Represent media items in tvOS grids |
| Outline views | macOS | An expandable hierarchical list | Show nested data with disclosure on macOS |
| Split views | iOS, iPadOS, macOS, visionOS | Two or three side-by-side panes | Master and detail, multi-column layouts |
| Tab views | macOS, visionOS | Switches between panes using tabs | Group settings or content into tabbed panes |

## Menus and actions

| Component | Platforms | What it is | When to use |
|---|---|---|---|
| Activity views | iOS, iPadOS, macOS, visionOS | The system share sheet | Share or act on the current content |
| Buttons | all | A control that performs an action when activated | Trigger any action (refreshed under Liquid Glass) |
| Context menus | iOS, iPadOS, macOS, visionOS | A long-press or right-click menu of actions | Offer contextual actions on an item |
| Dock menus | macOS | A menu from the app's Dock icon | Quick actions from the Dock |
| Edit menus | iOS, iPadOS, visionOS | Cut, copy, paste, and text actions | Selection and text actions |
| Menus | all | A list of commands or options | Group commands compactly |
| Pop-up buttons | iOS, iPadOS, macOS, visionOS | A button showing mutually exclusive choices | Pick one value from a short list |
| Pull-down buttons | iOS, iPadOS, macOS, visionOS | A button showing a menu of actions | Offer a compact set of actions |
| The menu bar | macOS | The app-wide command bar at the top of the screen | Expose the full command set on macOS |
| Toolbars | iOS, iPadOS, macOS, visionOS | A bar of frequent actions and controls | Frequent commands (refreshed under Liquid Glass) |

## Navigation and search

| Component | Platforms | What it is | When to use |
|---|---|---|---|
| Navigation bars | iOS, iPadOS, visionOS | A top bar with title and navigation controls | Title, back, and actions in a hierarchy |
| Path controls | macOS | Shows and moves through a file path | Display the current location in a hierarchy |
| Search fields | all | A field for entering search text | Let people search content |
| Sidebars | iPadOS, macOS, visionOS | A side list of top-level destinations | Top-level navigation (new corner radii in the latest design) |
| Tab bars | iOS, iPadOS, tvOS, visionOS | A bar that switches top-level views | Switch primary sections (now adaptive under Liquid Glass) |
| Token fields | macOS | A text field holding tokenized items | Enter multiple discrete values like recipients or tags |

## Presentation

| Component | Platforms | What it is | When to use |
|---|---|---|---|
| Action sheets | iOS, iPadOS | A sheet of choices tied to an action | Confirm or choose among action options |
| Alerts | all | A modal message that needs attention | Critical information or a confirmation |
| Page controls | iOS, iPadOS, tvOS, visionOS | Dots indicating position across pages | Show position in paged content |
| Panels | macOS | An auxiliary window such as an inspector | Float supporting tools beside content |
| Popovers | iOS, iPadOS, macOS, visionOS | A temporary view anchored to a control | Show focused content or controls in place |
| Scroll views | all | A scrollable container | Show content larger than the screen |
| Sheets | iOS, iPadOS, macOS, visionOS | A card or modal presented over content | A self-contained subtask or form |
| Windows | macOS, iPadOS, visionOS | A container for app content | Hold app content, resizable on macOS and visionOS |

## Selection and input

| Component | Platforms | What it is | When to use |
|---|---|---|---|
| Color wells | iOS, iPadOS, macOS | A control to pick a color | Choose a color value |
| Combo boxes | macOS | A text field plus a list to pick from | Pick a value or type a new one |
| Digit entry views | watchOS | A control for entering digits | Enter PINs or numbers on the watch |
| Pickers | all | A scrollable set of values | Choose from a fixed set of values |
| Segmented controls | iOS, iPadOS, macOS, tvOS, visionOS | A linear set of mutually exclusive buttons | Switch among a few options or modes |
| Sliders | iOS, iPadOS, macOS, visionOS | A track and thumb for a value in a range | Adjust a continuous value |
| Steppers | iOS, iPadOS, macOS, visionOS | Plus and minus to change a value | Fine increment or decrement |
| Text fields | all | Single-line text entry | Enter short text |
| Toggles | all | An on and off switch | Flip a single boolean setting |
| Virtual keyboards | iOS, iPadOS, tvOS, visionOS | The on-screen keyboard | Text entry without a hardware keyboard |

## Status

| Component | Platforms | What it is | When to use |
|---|---|---|---|
| Gauges | iOS, iPadOS, macOS, watchOS, visionOS | Shows a value within a range | Display a measured level |
| Progress indicators | all | A bar or spinner showing activity | Show determinate or indeterminate progress |
| Rating indicators | macOS | Stars representing a rating | Capture or show a rating |

## System experiences

| Component | Platforms | What it is | When to use |
|---|---|---|---|
| Complications | watchOS | Glanceable data on watch faces | Show app info on the watch face |
| Controls | iOS, iPadOS | Quick toggles and actions in Control Center, Lock Screen, and the Action button | Expose a fast action system-wide |
| Home Screen quick actions | iOS, iPadOS | Long-press shortcuts on the app icon | Offer the top few actions from the icon |
| Live Activities | iOS, iPadOS | Live-updating Lock Screen and Dynamic Island info | Track an ongoing event in real time |
| Notifications | all | System banners and alerts | Inform about events while the app is closed |
| Status bars | iOS, iPadOS | The top system information strip | Manage the appearance of the status area |
| Top Shelf | tvOS | Featured content above the top row | Showcase content for a focused app |
| Watch faces | watchOS | The watch face design | Host complications and glanceable context |
| Widgets | iOS, iPadOS, macOS, watchOS, visionOS | Glanceable Home and Lock Screen views | Show key info outside the app |
# Foundations

The cross-cutting design topics Apple documents under Foundations. Names are
Apple's. The descriptions are this project's own paraphrase.

Verify the latest at
https://developer.apple.com/design/human-interface-guidelines/foundations

| Topic | What it is | Key rule, when it matters |
|---|---|---|
| Liquid Glass | The current translucent design language across all platforms | Lead with content; pick the glass treatment that keeps content legible; respect the opacity setting |
| Materials | System background and glass finishes, including Liquid Glass and vibrancy | Use system materials so foreground content stays legible over varied backgrounds |
| Accessibility | Designing so everyone can use the app | Support Dynamic Type, VoiceOver, contrast, and Reduce Motion; test with assistive tech |
| App icons | The icon that represents the app | Use the layered Icon Composer format; keep it simple and legible at every size |
| Branding | Expressing a brand within Apple's UI | Stay restrained, let content lead, never imitate system UI to mislead |
| Color | System and custom color | Prefer semantic system colors; meet contrast; support light and dark |
| Dark Mode | The dark appearance | Provide both appearances; test legibility and assets in each |
| Icons | Iconography beyond the app icon | Prefer SF Symbols; keep meaning clear and consistent |
| Images | Photos and graphics in the UI | Provide correct resolutions; respect aspect and safe areas; add alternative text |
| Immersive experiences | Full-space spatial experiences on visionOS | Use depth and scale responsibly; keep comfort and an easy way out |
| Inclusion | Designing for a wide range of people | Avoid bias; use inclusive language and representation |
| Layout | Arranging content and controls | Respect safe areas and margins; adapt across size classes; align to a grid |
| Motion | Animation and transitions | Use motion to clarify, not distract; honor Reduce Motion |
| Privacy | Handling personal data respectfully | Request the minimum, explain why, follow platform privacy rules |
| Right to left | Mirroring the interface for RTL languages | Mirror layout and controls; keep numerals and certain glyphs correct |
| SF Symbols | Apple's system symbol library | Use symbols for icons; match symbol weight to text; respect rendering modes |
| Spatial layout | Arranging content in 3D space on visionOS | Place content at a comfortable depth and angle; keep it within the field of view |
| Typography | Type with San Francisco and New York | Use Dynamic Type and the built-in text styles; keep hierarchy clear |
| Writing | UI text and tone of voice | Be clear, brief, and consistent; write for the person, not the system |
# Patterns

The interaction patterns Apple documents under Patterns. Names are Apple's. The
descriptions are this project's own paraphrase.

Verify the latest at
https://developer.apple.com/design/human-interface-guidelines/patterns

| Pattern | What it is | When to use, key guidance |
|---|---|---|
| Charting data | Presenting data visually | Choose the chart that fits the data; label it and make it accessible |
| Collaboration and sharing | Letting people share and co-edit | Use the share sheet and system collaboration; show presence clearly |
| Drag and drop | Moving content by dragging | Give clear drop targets and feedback; support within and across apps |
| Entering data | Forms and input | Keep typing low; validate gently; use the right keyboard and pickers |
| Feedback | Telling people what happened | Confirm actions; show progress and errors clearly; use haptics sparingly |
| File management | Browsing and organizing files | Use the system document and file pickers; respect iCloud and Files |
| Going full screen | Full-screen modes | Make entering and exiting obvious; keep essential controls reachable |
| Launching | The app launch experience | Show a fast launch screen; restore state; avoid heavy work at launch |
| Live-viewing apps | Real-time shared viewing on visionOS | Keep latency low and presence clear |
| Loading | Showing content is on the way | Use skeletons or progress; never a blank stuck screen; allow retry |
| Managing accounts | Sign in, sign up, sign out | Offer Sign in with Apple; allow easy sign-out and in-app account deletion |
| Managing notifications | Asking for and sending notifications | Ask at the right moment; keep them useful and easy to turn off |
| Modality | Modal versus non-modal flows | Use modality for a focused, self-contained task; give a clear way out |
| Multitasking | Running alongside other apps on iPad | Support Split View, Slide Over, and Stage Manager where relevant |
| Offering help | In-app help and guidance | Make help easy to find; prefer inline tips (TipKit) over manuals |
| Onboarding | The first-run experience | Reach value fast; keep steps few and skippable; teach in context |
| Playing audio | Audio playback | Use the system audio session; show now-playing; respect silent mode and routes |
| Playing haptics | Tactile feedback | Use system haptics with meaning; do not overuse; honor the person's settings |
| Playing video | Video playback | Use the system player; support Picture in Picture, captions, and AirPlay |
| Printing | Printing content | Use the system print flow; offer sensible defaults and a preview |
| Ratings and reviews | Asking for App Store ratings | Ask after a good moment; use the system prompt; do not nag |
| Searching | Finding content | Offer search with suggestions and clear results; support scopes |
| Settings | App configuration | Keep settings minimal; use system patterns; ship sensible defaults |
| Undo and redo | Reversing actions | Support undo widely; make destructive actions reversible or confirmed |
| Workouts | Fitness sessions on watchOS | Use Always On display, quick controls, and reliable tracking |
# Inputs

The ways people give input that Apple documents under Inputs. Names are Apple's.
The descriptions are this project's own paraphrase.

Verify the latest at
https://developer.apple.com/design/human-interface-guidelines/inputs

Platform key. iOS, iPadOS, macOS, watchOS, tvOS, visionOS.

| Input | Platforms | What it is | When to use |
|---|---|---|---|
| Action button | iOS (Pro), Apple Watch Ultra | A configurable hardware button | Map it to one fast, frequent action |
| Apple Pencil and Scribble | iPadOS | Pencil input and handwriting to text | Drawing, marking up, and handwritten entry |
| Buttons (hardware) | iOS, iPadOS, watchOS | Physical side, volume, and crown buttons | Respect system behavior, do not override |
| Camera Control | iOS (iPhone 16 and later) | A press-and-swipe camera control | Camera capture and quick camera actions |
| Digital Crown | watchOS, visionOS | A rotating input | Scroll, adjust values, and precise input |
| Eyes | visionOS | Gaze as a targeting input | Pair look with pinch; design large comfortable targets |
| Focus and selection | tvOS, visionOS, keyboard | The focus model for non-touch input | Make the focused item obvious; design a clear focus order |
| Game controllers | iOS, iPadOS, macOS, tvOS, visionOS | Physical game controllers | Support standard layouts; show the correct glyphs |
| Gestures | iOS, iPadOS, visionOS | Touch and spatial gestures | Use standard gestures; avoid clashing with system gestures |
| Gyroscope and accelerometer | iOS, iPadOS, watchOS | Motion sensors | Use motion input sparingly and offer a non-motion alternative |
| Keyboards | all | Hardware and on-screen keyboards | Support shortcuts; pick the right on-screen keyboard type |
| Nearby Interaction | iOS | Ultra Wideband ranging and direction | Find and interact with nearby devices |
| Pointing devices | iPadOS, macOS, visionOS | Mouse, trackpad, and pointer | Support hover and precise pointer effects |
| Remotes | tvOS | The Siri Remote and other remotes | Design for clicks and swipes; keep focus movement simple |
| Siri | iOS, iPadOS, macOS, watchOS, tvOS | Voice assistant and intents | Expose key actions as App Intents and shortcuts |
| Spatial interactions | visionOS | Look, pinch, reach, and direct touch | Design comfortable targets and clear feedback in space |
# Technologies

The Apple technologies and services you design for, documented under
Technologies. The last column notes whether Apple ships a downloadable design
template or glyph for it (see `10-resources-downloads.md` for the files). Names
are Apple's. The descriptions are this project's own paraphrase.

Verify the latest at
https://developer.apple.com/design/human-interface-guidelines/technologies

| Technology | What it is | When to use | Template or glyph |
|---|---|---|---|
| AirPlay | Streams audio and video to other devices | Offer AirPlay for media playback | Glyph |
| Always On | The dimmed always-on display | Keep key info legible while dimmed | no |
| App Clips | A small part of an app that runs without install | Offer a fast task from a link, NFC, or code | Template |
| Apple Pay | In-app and web payments | Offer fast, private checkout | Template |
| Apple Wallet | Passes, tickets, cards, and keys | Add passes and cards to Wallet | Template |
| AR (ARKit and RealityKit) | Virtual content placed in the real world | Place virtual content in the person's space | ARKit glyph |
| CarPlay | Apple's in-car interface | Offer driving-safe audio, maps, and comms | Framework templates |
| Game Center | Apple's gaming service | Add leaderboards, achievements, and multiplayer | Icon and glyph |
| Apple Intelligence | On-device and private-cloud generative features | Use system writing, image, and intent features responsibly | no |
| HealthKit | Health and fitness data | Read and write health data with consent | no |
| HomeKit | Home automation | Control accessories and scenes | Icon and glyph |
| iCloud | Sync and storage | Keep data in sync across a person's devices | no |
| ID Verifier and Tap to Pay | Read IDs and accept contactless payments on iPhone | Verify IDs or take payments without extra hardware | Tap to Pay template |
| In-App Purchase | Selling digital goods | Sell content and subscriptions per App Store rules | no |
| Live Activities | Live Lock Screen and Dynamic Island updates | Track an ongoing event live | Component and template |
| Live Photos | Motion photos | Capture and show Live Photos | no |
| Machine Learning | On-device models via Core ML | Run models privately on device | no |
| Maps | Apple Maps and MapKit | Show maps, places, and directions | no |
| Messages for Business | Chat with businesses in Messages | Offer support and commerce in Messages | no |
| NFC | Near-field reading and writing | Read tags and support contactless | no |
| Photo editing | Editing extensions for Photos | Offer edits inside the Photos app | no |
| ResearchKit | Apps for medical and health research | Build consented research studies | no |
| SharePlay | Shared experiences over FaceTime | Let people watch, listen, or do things together | no |
| ShazamKit | Audio recognition | Identify music and custom audio | no |
| Sign in with Apple | Private account creation and sign-in | Offer fast, private sign-in | Buttons template and logo |
| Siri and App Shortcuts | Voice and shortcut actions | Expose actions as intents and shortcuts | Template |
| TipKit | In-app tips | Teach features in context | Template |
| Widgets | Glanceable extensions | Show key info outside the app | Component |
# Designing for each platform

The defining design traits of each Apple platform, from the "Designing for"
theme pages. Names are Apple's. The descriptions are this project's own
paraphrase.

Verify the latest at
https://developer.apple.com/design/human-interface-guidelines/platforms

| Platform | Defining traits | What to prioritize |
|---|---|---|
| Designing for iOS | Touch-first, focused, one main task per screen, mostly portrait | Clarity, content, quick tasks, one-handed reach |
| Designing for iPadOS | More screen space, multitasking, pointer and Pencil, sidebars | Use the space, support multitasking, pointer, keyboard, and Pencil |
| Designing for macOS | Windows, the menu bar, pointer precision, higher density | The full command set, keyboard, multiple windows, precise pointer |
| Designing for watchOS | Tiny screen, glanceable, Digital Crown, Always On | Brevity, complications, quick actions, Always On legibility |
| Designing for tvOS | Across-the-room, focus-based, remote input, large type | Focus clarity, large legible type, simple navigation, Top Shelf |
| Designing for visionOS | Spatial, depth, eyes and hands, windows and volumes | Comfort, depth and scale, gaze-and-pinch targets, passthrough respect |
| Designing for games | Immersive, performance-first, controller and touch | Performance, input options, accessibility, fast onboarding |
| Designing for CarPlay | In-car, driving-safe, glanceable, voice-first | Few glances, large targets, Siri, the provided templates |
# Downloadable resources

Every resource Apple publishes on https://developer.apple.com/design/resources/,
by name, with where it comes from. Run `tools/fetch-assets.sh` to pull the
direct-download files into the local `assets/` folder (never committed). The
UI Kits that live only on Sketch Cloud or Figma Community are opened in those
apps, not downloaded as files.

For the real file names and Sketch symbol names inside each downloaded asset, see
`_extracted/` (for example the tvOS UI library has 1,125 symbols, visionOS 923).

## UI Kits

| Kit | Platform | Formats | How to get it |
|---|---|---|---|
| iOS and iPadOS 27 UI Kit | iOS, iPadOS | Figma, Sketch | Open in app. Sketch Cloud `sketch.com/s/04c24d8b-38fb-4afb-8836-36617e022f02`, Figma Community |
| macOS 27 UI Kit | macOS | Figma, Sketch | Open in app. Sketch Cloud `sketch.com/s/57153a31-3379-4737-8ac6-dbfd6525f052`, Figma Community |
| watchOS 26 UI Kit | watchOS | Figma, Sketch | Open in app. Sketch Cloud `sketch.com/s/2b12618d-596c-41fd-8488-132bff9535e7`, Figma Community |
| visionOS 26 UI Kit | visionOS | Figma, Sketch | Open in app. Sketch Cloud `sketch.com/s/eb13bfe1-2ddb-4f87-b92c-740a36abed7a`, Figma Community |
| tvOS 18 UI Kit (Sketch Library) | tvOS | Sketch | Direct download (DMG). 1,125 symbols, see `_extracted/ui-kits` |
| visionOS 2 UI Kit (Sketch Library) | visionOS | Sketch, Figma | Direct download (DMG). 923 symbols, see `_extracted/ui-kits` |

## App-icon templates

| Template | Platforms | Formats | How to get it |
|---|---|---|---|
| App Icon Template 27 | iOS, iPadOS, watchOS | Figma, Sketch, Photoshop, Illustrator | Direct download (Photoshop and Illustrator DMG), plus Figma and Sketch Cloud |
| Icon Composer | iPhone, iPad, Mac, Apple Watch | App | Download from Apple Developer downloads. Builds layered Liquid Glass icons |

## Technology templates (open in Figma or Sketch)

| Template | Formats | Sketch Cloud |
|---|---|---|
| App Clips | Figma, Sketch | `sketch.com/s/e6ed1af0-508c-4fd5-bc6f-05f7ccb91c6e` |
| Apple Pay | Figma, Sketch | `sketch.com/s/b0fa95e1-e12d-4694-895f-a70f39b8f313` |
| Camera Control | Sketch | `sketch.com/s/85a0f9d2-d76c-42f9-b681-6225882d8024` |
| Live Activities | Figma, Sketch | `sketch.com/s/d1e8992f-14c2-4eef-b29d-24a32c0c0ef9` |
| Messages (iMessage Apps and Stickers) | Figma, Sketch | `sketch.com/s/d6cd3d23-7aec-43d5-acb9-52f720ff48b7` |
| Sign in with Apple (buttons) | Figma, Sketch | `sketch.com/s/7cd7dbf4-41b2-4e90-bb00-2796ced3cf2b` |
| Siri and App Shortcuts | Figma, Sketch | `sketch.com/s/84ba051b-c6ad-48c5-8106-28185947754a` |
| Tap to Pay on iPhone | Figma, Sketch | `sketch.com/s/fbd2fa90-fadd-403a-b319-0f4d7c04ae5f` |
| TipKit | Figma, Sketch | `sketch.com/s/b99f22e1-235e-481b-9ccd-aa7d8f31fedc` |
| Wallet | Figma, Sketch | `sketch.com/s/dd2ce40a-097e-486b-9053-b60088e1d6c3` |

## Fonts (direct download)

| Font | Used for |
|---|---|
| SF Pro | System font for iOS, iPadOS, macOS, tvOS |
| SF Compact | System font for watchOS, tuned for small sizes |
| SF Mono | Fixed-width font, used in Xcode |
| New York | Serif companion to San Francisco |
| SF Arabic | Arabic system font |
| SF Armenian | Armenian system font |
| SF Georgian | Georgian system font |
| SF Hebrew | Hebrew system font |

## SF Symbols (direct download)

| Library | Notes |
|---|---|
| SF Symbols 8 (beta) | 7,000-plus symbols, nine weights, three scales, multi-layer for motion. Needs the SF Symbols app on macOS |
| SF Symbols 7 | Symbol library with localized designs for 20-plus scripts |

## Glyphs, icons, and logos (direct download)

| Asset | Formats | Real file names |
|---|---|---|
| Add Apple Watch Face | PNG, PDF, SVG | see `_extracted/glyphs` |
| AirPlay | PDF | see `_extracted/glyphs` |
| Apple Health icon | PNG | see `_extracted/glyphs` |
| ARKit badge and glyph | PDF | see `_extracted/glyphs` |
| Game Center | PNG, PDF | see `_extracted/glyphs` |
| HomeKit icon and glyph | PNG, PDF | see `_extracted/glyphs` |
| Sign in with Apple logo | PNG, PDF, SVG | see `_extracted/glyphs` |
| Siri icons | PNG | see `_extracted/glyphs` |

## Product bezels (direct download, device frames)

iPhone 17, iPhone 16, iPad Pro (M5), iPad Air (M4), iPad (A16), iPad mini (A17
Pro), MacBook Pro M5, MacBook Air M5, MacBook Neo, iMac (M4), Studio Displays,
Apple Watch Series 11, Apple Watch Ultra 3 (2025), Apple Watch Ultra 2 (2024),
Apple TV, and the Keynote Live Video product bezel. Real frame file names are in
`_extracted/bezels`.

## Platform templates (direct download)

| Template | Platform | Formats |
|---|---|---|
| tvOS 18 Design Templates | tvOS | Sketch (892 symbols, see `_extracted/tvos`) |
| tvOS 18 Production Templates | tvOS | Sketch, Photoshop |
| visionOS 2 Design Templates | visionOS | Sketch (900 symbols, see `_extracted/visionos`) |

## Tools

| Tool | Platform | Notes |
|---|---|---|
| Icon Composer | macOS | Builds layered Liquid Glass app icons |
| Parallax Previewer | tvOS, visionOS | Previews parallax effects for static images |
| Parallax Exporter (Photoshop plug-in) | tvOS, visionOS | Exports layered parallax images. The macOS plug-in zip was unavailable at fetch time, treat as reference |
