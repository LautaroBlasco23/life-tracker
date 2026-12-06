# Changelog

## [3.2.0](https://github.com/LautaroBlasco23/life-tracker/compare/v3.1.1...v3.2.0) (2026-12-06)


### Features

* **backend:** replace the Go API with the Rust rewrite ([#171](https://github.com/LautaroBlasco23/life-tracker/issues/171)) ([c307cb8](https://github.com/LautaroBlasco23/life-tracker/commit/c307cb89c6888497104c02cd4bc62074fbab889e))
* **dev:** working note image uploads in the make dev fast lane ([#154](https://github.com/LautaroBlasco23/life-tracker/issues/154)) ([b3481a0](https://github.com/LautaroBlasco23/life-tracker/commit/b3481a063f3dc94448dd867a96615e34773807a2))
* **mobile:** add sticky notes tab and refine segmented controls ([#172](https://github.com/LautaroBlasco23/life-tracker/issues/172)) ([f36f2ce](https://github.com/LautaroBlasco23/life-tracker/commit/f36f2ceced4b091c4fb9f0cc7a127eca6f5af076))


### Bug Fixes

* **frontend:** translate activity enum labels across forms and lists ([#166](https://github.com/LautaroBlasco23/life-tracker/issues/166)) ([430c2c8](https://github.com/LautaroBlasco23/life-tracker/commit/430c2c8e2aca0dbcbab94171e2d18c496014fc55))
* **mobile:** render toasts above the bottom nav ([#159](https://github.com/LautaroBlasco23/life-tracker/issues/159)) ([f9990cf](https://github.com/LautaroBlasco23/life-tracker/commit/f9990cf80b92a55f3a5a795946417085e0f4ec8f))
* **mobile:** show bottom nav and selected avatar on the profile screen ([#158](https://github.com/LautaroBlasco23/life-tracker/issues/158)) ([a90bd4c](https://github.com/LautaroBlasco23/life-tracker/commit/a90bd4cc938d2d9912cda2927feec4ee0c88c741))


### Documentation

* **mobile:** document e2e suite, unit tests and coverage matrix ([#157](https://github.com/LautaroBlasco23/life-tracker/issues/157)) ([7196f1d](https://github.com/LautaroBlasco23/life-tracker/commit/7196f1d23b9e9a13680422a6de49436895744eb4))


### Miscellaneous Chores

* **deps-dev:** bump jsdom from 30.1.3 to 31.0.1 in /frontend ([#148](https://github.com/LautaroBlasco23/life-tracker/issues/148)) ([a3cc0ae](https://github.com/LautaroBlasco23/life-tracker/commit/a3cc0ae868d987eca25ea9cffecb9d893dca3172))
* **deps:** bump actions/setup-java from 6.2.0 to 6.3.0 ([#145](https://github.com/LautaroBlasco23/life-tracker/issues/145)) ([613fa23](https://github.com/LautaroBlasco23/life-tracker/commit/613fa23c0e649aa891545000ab7c8552250976e1))
* **deps:** bump dorny/paths-filter from 3.0.4 to 4.0.3 ([#146](https://github.com/LautaroBlasco23/life-tracker/issues/146)) ([c541cc0](https://github.com/LautaroBlasco23/life-tracker/commit/c541cc0966c36973774b37e1e59eaab689eab5da))
* **deps:** bump the go-minor-patch group in /backend with 7 updates ([#149](https://github.com/LautaroBlasco23/life-tracker/issues/149)) ([e52def4](https://github.com/LautaroBlasco23/life-tracker/commit/e52def4ab11c5731888472c11282f7923ae3a9c6))
* **deps:** bump the npm-minor-patch group in /frontend with 4 updates ([#147](https://github.com/LautaroBlasco23/life-tracker/issues/147)) ([90b62be](https://github.com/LautaroBlasco23/life-tracker/commit/90b62be354d725a31d2de6e882c8e88f56ed821e))

## [3.1.1](https://github.com/LautaroBlasco23/life-tracker/compare/v3.1.0...v3.1.1) (2026-11-19)


### Bug Fixes

* **frontend:** pin Turbopack root and harden web storage detection for Node 25 ([#152](https://github.com/LautaroBlasco23/life-tracker/issues/152)) ([00e8fb2](https://github.com/LautaroBlasco23/life-tracker/commit/00e8fb2a3fa6035ddd4d54ab8a0778a77073aa0a))

## [3.1.0](https://github.com/LautaroBlasco23/life-tracker/compare/v3.0.0...v3.1.0) (2026-11-19)


### Features

* **mobile-notes:** live markdown, debounced autosave and gallery image attach ([#141](https://github.com/LautaroBlasco23/life-tracker/issues/141)) ([9536cd6](https://github.com/LautaroBlasco23/life-tracker/commit/9536cd6e9210e7fcef8c68e709ef3dad8a7464e4))
* **mobile:** redesign activities UI with section accents, action tiles and bottom navigation ([#131](https://github.com/LautaroBlasco23/life-tracker/issues/131)) ([3b79a0b](https://github.com/LautaroBlasco23/life-tracker/commit/3b79a0b6acd60f2bde6fa9ddc8a613cf9ed9f6bf))
* **mobile:** signed release APK via make generate-apk ([#130](https://github.com/LautaroBlasco23/life-tracker/issues/130)) ([c50667b](https://github.com/LautaroBlasco23/life-tracker/commit/c50667b33915e1b5cecfa7b9a7acee67cbfd2eeb))
* **mobile:** signed release APK via make generate-apk ([#134](https://github.com/LautaroBlasco23/life-tracker/issues/134)) ([b039bfe](https://github.com/LautaroBlasco23/life-tracker/commit/b039bfe496514acafe9eeaff24d540609e5bb084))
* **mobile:** single-line scrollable period chips on time screen ([#140](https://github.com/LautaroBlasco23/life-tracker/issues/140)) ([c0fe6b3](https://github.com/LautaroBlasco23/life-tracker/commit/c0fe6b354ec7c8cb1caee00493f8bef0aa620a65))
* **notes:** live markdown editor with autosave and image paste ([#139](https://github.com/LautaroBlasco23/life-tracker/issues/139)) ([fcfd3e2](https://github.com/LautaroBlasco23/life-tracker/commit/fcfd3e251a7ccb33caf98700c0ffbcb7a14d3deb))
* **web:** add automated app demo video pipeline and commit the demo ([#132](https://github.com/LautaroBlasco23/life-tracker/issues/132)) ([2b73711](https://github.com/LautaroBlasco23/life-tracker/commit/2b737118a0ccf353991b39dd31df2dd3f81a9982))


### Bug Fixes

* **ci:** resolve frontend Docker image name from DOCKERHUB_USERNAME secret ([#150](https://github.com/LautaroBlasco23/life-tracker/issues/150)) ([ed96173](https://github.com/LautaroBlasco23/life-tracker/commit/ed96173cff9707eb7c0f7bdd463bf239bf519416))
* **frontend:** make notes sidebar row fully clickable and draggable ([#143](https://github.com/LautaroBlasco23/life-tracker/issues/143)) ([b85c9dd](https://github.com/LautaroBlasco23/life-tracker/commit/b85c9ddd6a6b6b90d5d963e88e072ab1b74ce512))
* **make:** auto-seed .env in fresh worktrees for dev entry points ([#142](https://github.com/LautaroBlasco23/life-tracker/issues/142)) ([2fdb303](https://github.com/LautaroBlasco23/life-tracker/commit/2fdb303ae92bfc279dc4b5b3c0c7bb2915792650))


### Documentation

* embed README demo video as GitHub-uploaded inline player ([#137](https://github.com/LautaroBlasco23/life-tracker/issues/137)) ([8f42637](https://github.com/LautaroBlasco23/life-tracker/commit/8f4263792307bbfb5ead42d001b7ec984dc72bd6))
* fix README demo embed for GitHub hosting and drop App Images ([#133](https://github.com/LautaroBlasco23/life-tracker/issues/133)) ([9dd7c6c](https://github.com/LautaroBlasco23/life-tracker/commit/9dd7c6cad5165d3578313807e1b038426909bfe0))
* host README demo video as release asset so the link works on GitHub ([#136](https://github.com/LautaroBlasco23/life-tracker/issues/136)) ([8532204](https://github.com/LautaroBlasco23/life-tracker/commit/8532204fd6b4a1673f352acbcb9f93179caec441))


### Miscellaneous Chores

* remove completed migration plans and unused assets ([#138](https://github.com/LautaroBlasco23/life-tracker/issues/138)) ([b16d77c](https://github.com/LautaroBlasco23/life-tracker/commit/b16d77cda4d08bc3bd14db8a973d09de7574512b))

## [3.0.0](https://github.com/LautaroBlasco23/life-tracker/compare/v2.1.0...v3.0.0) (2026-11-13)


### ⚠ BREAKING CHANGES

* **mobile:** POST/PATCH /routines no longer accept 'status' and routine responses no longer include it. Old clients sending status are unaffected (the field is ignored).

### Features

* **mobile:** add nav header to profile screen; remove API URL section ([#126](https://github.com/LautaroBlasco23/life-tracker/issues/126)) ([e225ea8](https://github.com/LautaroBlasco23/life-tracker/commit/e225ea8ea3921cdeebd88d57e5a7eca7a0894640))
* **mobile:** UI polish — design tokens, bottom sheets, contrast and nav fixes ([#118](https://github.com/LautaroBlasco23/life-tracker/issues/118)) ([c2e96f9](https://github.com/LautaroBlasco23/life-tracker/commit/c2e96f91ff5aa26d78429c1e2cad567c686f1100))
* **onboarding:** add first-run guide with starter activity and finance templates (web) ([#119](https://github.com/LautaroBlasco23/life-tracker/issues/119)) ([a5c1937](https://github.com/LautaroBlasco23/life-tracker/commit/a5c1937b0286472ab4810d32f65b260d37f6c270))


### Bug Fixes

* **backend:** bump klauspost/compress to v1.20.2 to address GO-2026-6865 ([#115](https://github.com/LautaroBlasco23/life-tracker/issues/115)) ([22c57df](https://github.com/LautaroBlasco23/life-tracker/commit/22c57df7ea6ba3b93f9bff25f37f3a38caa8b2e4))
* **mobile:** stop routine form modals crashing on open; feat(templates): kind + category dropdowns ([#120](https://github.com/LautaroBlasco23/life-tracker/issues/120)) ([de90231](https://github.com/LautaroBlasco23/life-tracker/commit/de90231d5055d14ebe0a0da8e1cd8fb35d808b1d))


### Miscellaneous Chores

* **deps-dev:** bump @types/node from 22.18.6 to 26.6.5 in /frontend ([#103](https://github.com/LautaroBlasco23/life-tracker/issues/103)) ([35e3396](https://github.com/LautaroBlasco23/life-tracker/commit/35e3396ab6daf5bd626b1a131f801e91aac1eb81))
* **deps-dev:** bump vitest ([#116](https://github.com/LautaroBlasco23/life-tracker/issues/116)) ([8675491](https://github.com/LautaroBlasco23/life-tracker/commit/8675491a0eea3db3288cb01b1bd5bb31f0bd7e0f))
* **deps:** bump @hookform/resolvers from 6.0.0 to 7.0.0 in /frontend ([#110](https://github.com/LautaroBlasco23/life-tracker/issues/110)) ([5ae360b](https://github.com/LautaroBlasco23/life-tracker/commit/5ae360b81332ac91ad20cab443cdba474bc897a0))
* **deps:** bump amannn/action-semantic-pull-request ([#122](https://github.com/LautaroBlasco23/life-tracker/issues/122)) ([d54bea1](https://github.com/LautaroBlasco23/life-tracker/commit/d54bea192dfb9e01752c84ce0d0d8afd46ea5ff2))
* **deps:** bump docker/login-action from 4.6.0 to 4.7.0 ([#97](https://github.com/LautaroBlasco23/life-tracker/issues/97)) ([11ff9f2](https://github.com/LautaroBlasco23/life-tracker/commit/11ff9f2271664bde3f7712b7227ac0df14265a0a))
* **deps:** bump docker/login-action from 4.7.0 to 4.8.0 ([#121](https://github.com/LautaroBlasco23/life-tracker/issues/121)) ([18d0d2b](https://github.com/LautaroBlasco23/life-tracker/commit/18d0d2bc52cc9a885ca980d6f6e9c8024f30fb01))
* **deps:** bump github.com/xuri/excelize/v2 in /backend ([#125](https://github.com/LautaroBlasco23/life-tracker/issues/125)) ([cd030df](https://github.com/LautaroBlasco23/life-tracker/commit/cd030dfd1fa928de602ec16e33ab98e01bf4b68c))
* **deps:** bump next from 15.5.28 to 16.4.3 in /frontend ([#101](https://github.com/LautaroBlasco23/life-tracker/issues/101)) ([610b082](https://github.com/LautaroBlasco23/life-tracker/commit/610b0824ac474b0d9f07cb6512cdf9ad5e5c14a2))
* **deps:** bump react-native-gesture-handler from 2.32.0 to 3.4.0 ([#100](https://github.com/LautaroBlasco23/life-tracker/issues/100)) ([63e3372](https://github.com/LautaroBlasco23/life-tracker/commit/63e3372ffc4ef1593869ab55807a248870d7f756))
* **deps:** bump react-resizable-panels in /frontend ([#102](https://github.com/LautaroBlasco23/life-tracker/issues/102)) ([f42d258](https://github.com/LautaroBlasco23/life-tracker/commit/f42d258d35a05ca1f7f63f1b79d0013f9e281644))
* **deps:** bump the go-minor-patch group in /backend with 5 updates ([#104](https://github.com/LautaroBlasco23/life-tracker/issues/104)) ([649c4e1](https://github.com/LautaroBlasco23/life-tracker/commit/649c4e1397838ddb191c31557531cc11ad47b538))
* **deps:** bump the go-minor-patch group in /backend with 5 updates ([#124](https://github.com/LautaroBlasco23/life-tracker/issues/124)) ([0b39e0d](https://github.com/LautaroBlasco23/life-tracker/commit/0b39e0d61d85893707e69b78773c04cbc0aa32b8))
* **deps:** bump the go-minor-patch group in /backend with 6 updates ([#112](https://github.com/LautaroBlasco23/life-tracker/issues/112)) ([ba0cd1b](https://github.com/LautaroBlasco23/life-tracker/commit/ba0cd1b0ae97a95b55b87b9ce638ef1e06caca00))
* **deps:** bump the npm-minor-patch group across 1 directory with 11 updates ([#123](https://github.com/LautaroBlasco23/life-tracker/issues/123)) ([8aca0ee](https://github.com/LautaroBlasco23/life-tracker/commit/8aca0eecd654ed8525da7a3f60cb03b9bcf875e2))
* **deps:** bump the npm-minor-patch group across 1 directory with 3 updates ([#99](https://github.com/LautaroBlasco23/life-tracker/issues/99)) ([d1ad014](https://github.com/LautaroBlasco23/life-tracker/commit/d1ad0144061a9e4d7b7774b871deae6d19e7b841))

## [2.1.0](https://github.com/LautaroBlasco23/life-tracker/compare/v2.0.1...v2.1.0) (2026-10-28)


### Features

* **calendar:** week day selection for weekly series and drag-and-drop rescheduling ([#105](https://github.com/LautaroBlasco23/life-tracker/issues/105)) ([b2ed20d](https://github.com/LautaroBlasco23/life-tracker/commit/b2ed20d7a871e15fe196efd39cc5abf1390b80a7))


### Documentation

* stack README screenshots full-width below the fold ([#95](https://github.com/LautaroBlasco23/life-tracker/issues/95)) ([b0457c9](https://github.com/LautaroBlasco23/life-tracker/commit/b0457c92a1c4b53217ed9c78c8965b24f57aafcc))


### Miscellaneous Chores

* replace personal domains and Docker Hub handle with placeholders ([#106](https://github.com/LautaroBlasco23/life-tracker/issues/106)) ([d309fb4](https://github.com/LautaroBlasco23/life-tracker/commit/d309fb450b48e8c94b10d01aa3b802ee6a12cdc8))

## [2.0.1](https://github.com/LautaroBlasco23/life-tracker/compare/v2.0.0...v2.0.1) (2026-10-26)


### Bug Fixes

* **frontend:** honor PLAYWRIGHT_API_URL and E2E_SLOWMO_MS in e2e suite ([#91](https://github.com/LautaroBlasco23/life-tracker/issues/91)) ([5c896c3](https://github.com/LautaroBlasco23/life-tracker/commit/5c896c34b64dc1a84c960b5bdd694370929d06c0))


### Documentation

* add app images section to README ([#92](https://github.com/LautaroBlasco23/life-tracker/issues/92)) ([c848178](https://github.com/LautaroBlasco23/life-tracker/commit/c8481783d0b9e8b1d67904044dde01e4c26eeb97))
* improve README onboarding for new developers ([#94](https://github.com/LautaroBlasco23/life-tracker/issues/94)) ([8366631](https://github.com/LautaroBlasco23/life-tracker/commit/83666315855a3d909a4743cfac044c6c8d9ecdee))

## [2.0.0](https://github.com/LautaroBlasco23/life-tracker/compare/v1.3.0...v2.0.0) (2026-10-26)


### ⚠ BREAKING CHANGES

* remove Chrome extension and screen-time API ([#89](https://github.com/LautaroBlasco23/life-tracker/issues/89))

### Code Refactoring

* consistent test-&lt;component&gt; targets and docs/tests restructure ([#88](https://github.com/LautaroBlasco23/life-tracker/issues/88)) ([d32f451](https://github.com/LautaroBlasco23/life-tracker/commit/d32f451a5823575a1fe4fc6358578563b3c31c06))
* remove Chrome extension and screen-time API ([#89](https://github.com/LautaroBlasco23/life-tracker/issues/89)) ([23a1406](https://github.com/LautaroBlasco23/life-tracker/commit/23a140647f7156f57b8ff75d5fbbf30b1a096cde))

## [1.3.0](https://github.com/LautaroBlasco23/life-tracker/compare/v1.2.3...v1.3.0) (2026-10-25)


### Features

* **time:** add calendar tab with weekly schedule grid ([#85](https://github.com/LautaroBlasco23/life-tracker/issues/85)) ([92d00e5](https://github.com/LautaroBlasco23/life-tracker/commit/92d00e5d0f6bd0ad73f7d71c9b3bb7a3e0064922))


### Documentation

* restructure getting-started, backend and data-schemas pages ([#82](https://github.com/LautaroBlasco23/life-tracker/issues/82)) ([9994d16](https://github.com/LautaroBlasco23/life-tracker/commit/9994d16dd5b9541989e9ba37d72c606f52cc1884))


### Miscellaneous Chores

* **make:** add test-e2e-ui local browser E2E target ([#83](https://github.com/LautaroBlasco23/life-tracker/issues/83)) ([ac604a6](https://github.com/LautaroBlasco23/life-tracker/commit/ac604a6a4e39db5b193a7052e3f324f209d3d1ae))
* **make:** generate JWT_SECRET in setup and fail fast on placeholder secrets ([#84](https://github.com/LautaroBlasco23/life-tracker/issues/84)) ([f94b5ca](https://github.com/LautaroBlasco23/life-tracker/commit/f94b5ca0ef65a1d6aaa15239b6ee58ddf8388396))

## [1.2.3](https://github.com/LautaroBlasco23/life-tracker/compare/v1.2.2...v1.2.3) (2026-10-23)


### Bug Fixes

* **frontend:** self-host playfair display font ([#81](https://github.com/LautaroBlasco23/life-tracker/issues/81)) ([f598724](https://github.com/LautaroBlasco23/life-tracker/commit/f598724804ee7b70e1c2385d5af82b3e7f75520f))


### Miscellaneous Chores

* **deps-dev:** bump the npm-minor-patch group across 1 directory with 2 updates ([#78](https://github.com/LautaroBlasco23/life-tracker/issues/78)) ([d67d41c](https://github.com/LautaroBlasco23/life-tracker/commit/d67d41ced6d793cf431eac75682f5b637c498904))
* **deps:** bump @hookform/resolvers from 3.10.0 to 6.0.0 in /frontend ([#74](https://github.com/LautaroBlasco23/life-tracker/issues/74)) ([a0623d5](https://github.com/LautaroBlasco23/life-tracker/commit/a0623d518985b9c6923e8d935266cef4ece38aa5))
* **deps:** bump node from 22-alpine to 25-alpine in /frontend ([#70](https://github.com/LautaroBlasco23/life-tracker/issues/70)) ([4ef36d8](https://github.com/LautaroBlasco23/life-tracker/commit/4ef36d82b81b2dec6981ed5f33f4fc622cb5079e))
* **deps:** bump react-day-picker from 9.8.0 to 10.0.2 in /frontend ([#73](https://github.com/LautaroBlasco23/life-tracker/issues/73)) ([52e9402](https://github.com/LautaroBlasco23/life-tracker/commit/52e9402c1ac5fb7072dc00dd9ad5344f2b808360))
* **deps:** bump recharts from 2.15.4 to 3.10.1 in /frontend ([#72](https://github.com/LautaroBlasco23/life-tracker/issues/72)) ([5722cee](https://github.com/LautaroBlasco23/life-tracker/commit/5722ceef50a24d2a00babacf6b5cd6482189dc5b))

## [1.2.2](https://github.com/LautaroBlasco23/life-tracker/compare/v1.2.1...v1.2.2) (2026-10-22)


### Miscellaneous Chores

* **deps:** bump github.com/aws/aws-sdk-go-v2/service/secretsmanager ([#75](https://github.com/LautaroBlasco23/life-tracker/issues/75)) ([e0544be](https://github.com/LautaroBlasco23/life-tracker/commit/e0544be68e03246134a7d419bae816fb38eee340))

## [1.2.1](https://github.com/LautaroBlasco23/life-tracker/compare/v1.2.0...v1.2.1) (2026-10-22)


### Miscellaneous Chores

* **deps:** bump zod from 3.25.67 to 4.6.7 in /frontend ([#71](https://github.com/LautaroBlasco23/life-tracker/issues/71)) ([710a2d0](https://github.com/LautaroBlasco23/life-tracker/commit/710a2d01f89a890ce59c54fe7b14d9f6dbe5cfc5))
* **deps:** upgrade expo sdk to 58 with react-native 0.88 ([#76](https://github.com/LautaroBlasco23/life-tracker/issues/76)) ([35007d7](https://github.com/LautaroBlasco23/life-tracker/commit/35007d760ac8760ca17e76b3a4c08d1d6a9aac23))

## [1.2.0](https://github.com/LautaroBlasco23/life-tracker/compare/v1.1.4...v1.2.0) (2026-10-22)


### Features

* **notes:** add sticky notes with backend domain and shared service ([#68](https://github.com/LautaroBlasco23/life-tracker/issues/68)) ([f46ced1](https://github.com/LautaroBlasco23/life-tracker/commit/f46ced10a3e1859bfaa1bd689fd799b4744aca60))
* **ui:** unify page headers across web pages ([#65](https://github.com/LautaroBlasco23/life-tracker/issues/65)) ([d42b289](https://github.com/LautaroBlasco23/life-tracker/commit/d42b28931f9e15689712c1e2dc891d8530dcae95))


### Bug Fixes

* **deps:** bump github.com/xuri/excelize/v2 to patched version ([#66](https://github.com/LautaroBlasco23/life-tracker/issues/66)) ([f919fae](https://github.com/LautaroBlasco23/life-tracker/commit/f919fae682ed3370cf285106a186061bfe994ec8))


### Miscellaneous Chores

* **deps:** bump actions/setup-go from 5.6.0 to 7.0.0 ([#54](https://github.com/LautaroBlasco23/life-tracker/issues/54)) ([a958f9b](https://github.com/LautaroBlasco23/life-tracker/commit/a958f9bde6950c060d830c7a3233200a254a8ee9))
* **deps:** bump amannn/action-semantic-pull-request from 5 to 6 ([#53](https://github.com/LautaroBlasco23/life-tracker/issues/53)) ([b625fd7](https://github.com/LautaroBlasco23/life-tracker/commit/b625fd7765082d92eb7742bca853b844b3a11a63))
* **deps:** bump docker/metadata-action from 5.10.0 to 6.2.0 ([#41](https://github.com/LautaroBlasco23/life-tracker/issues/41)) ([29f3b98](https://github.com/LautaroBlasco23/life-tracker/commit/29f3b98368e23cd68ae2ab68868ad013476e9ecc))
* **deps:** bump gitleaks/gitleaks-action from 2.3.9 to 3.0.0 ([#52](https://github.com/LautaroBlasco23/life-tracker/issues/52)) ([088ec67](https://github.com/LautaroBlasco23/life-tracker/commit/088ec67b9ab406be4a7a18f0f12649f58b8d9a4e))
* **deps:** bump lucide-react from 0.454.0 to 1.59.0 in /frontend ([#58](https://github.com/LautaroBlasco23/life-tracker/issues/58)) ([ae79380](https://github.com/LautaroBlasco23/life-tracker/commit/ae793806929570f02505639bc46c34de2885fa42))
* **deps:** bump react and @types/react in /frontend ([#62](https://github.com/LautaroBlasco23/life-tracker/issues/62)) ([c625b0e](https://github.com/LautaroBlasco23/life-tracker/commit/c625b0ee7dabc36f2928ce0181dac66432a4dd10))
* **deps:** bump sonner from 1.7.4 to 2.0.8 in /frontend ([#60](https://github.com/LautaroBlasco23/life-tracker/issues/60)) ([3c5cdd9](https://github.com/LautaroBlasco23/life-tracker/commit/3c5cdd9a1d86d2a8faad49c0f53c47fbfaae3513))
* **deps:** bump the npm-minor-patch group across 1 directory with 33 updates ([#67](https://github.com/LautaroBlasco23/life-tracker/issues/67)) ([93bc55f](https://github.com/LautaroBlasco23/life-tracker/commit/93bc55fc06ea536926f6e8286ad2796a12b78a55))
* **deps:** group expo sdk major upgrades into one dependabot PR ([#69](https://github.com/LautaroBlasco23/life-tracker/issues/69)) ([5b8d30b](https://github.com/LautaroBlasco23/life-tracker/commit/5b8d30b47e63e8290e35e915a4e7714e27d08faf))

## [1.1.4](https://github.com/LautaroBlasco23/life-tracker/compare/v1.1.3...v1.1.4) (2026-10-14)


### Miscellaneous Chores

* **deps:** bump docker/login-action from 3.7.0 to 4.6.0 ([#39](https://github.com/LautaroBlasco23/life-tracker/issues/39)) ([b7f1a48](https://github.com/LautaroBlasco23/life-tracker/commit/b7f1a481ae68e7dae4a19491d5dfdbb9cf99d776))

## [1.1.3](https://github.com/LautaroBlasco23/life-tracker/compare/v1.1.2...v1.1.3) (2026-10-14)


### Miscellaneous Chores

* **deps-dev:** bump jest from 29.7.0 to 30.5.2 ([#10](https://github.com/LautaroBlasco23/life-tracker/issues/10)) ([5c87738](https://github.com/LautaroBlasco23/life-tracker/commit/5c877384455e45b3dfa520b78ced28a551743b6b))
* **deps-dev:** bump lint-staged from 16.2.3 to 17.6.0 in /frontend ([#18](https://github.com/LautaroBlasco23/life-tracker/issues/18)) ([1c6bebe](https://github.com/LautaroBlasco23/life-tracker/commit/1c6bebeeed629641fa4c2480fe2ce59095b1ab33))
* **deps:** bump @vercel/analytics from 1.5.0 to 2.0.1 in /frontend ([#16](https://github.com/LautaroBlasco23/life-tracker/issues/16)) ([3a7d7d0](https://github.com/LautaroBlasco23/life-tracker/commit/3a7d7d0d1c9b801db5d0f8de2a7ad41915113a32))
* **deps:** bump actions/checkout from 4.4.0 to 7.0.1 ([#5](https://github.com/LautaroBlasco23/life-tracker/issues/5)) ([1e03870](https://github.com/LautaroBlasco23/life-tracker/commit/1e03870a32ba22020c4585168fcc1445e38c817e))
* **deps:** bump actions/setup-node from 4.4.0 to 7.1.0 ([#3](https://github.com/LautaroBlasco23/life-tracker/issues/3)) ([15c757e](https://github.com/LautaroBlasco23/life-tracker/commit/15c757e80d292a77e639d676beb9609543077e23))
* **deps:** bump actions/upload-artifact from 4.6.2 to 7.0.2 ([#4](https://github.com/LautaroBlasco23/life-tracker/issues/4)) ([b917c41](https://github.com/LautaroBlasco23/life-tracker/commit/b917c41f67686872b3e571e2a1d2d860f8422e69))
* **deps:** bump alpine from 3.22 to 3.24 in /backend ([#7](https://github.com/LautaroBlasco23/life-tracker/issues/7)) ([3645fc3](https://github.com/LautaroBlasco23/life-tracker/commit/3645fc326b8312d33f8c247790407c88b27db6da))
* **deps:** bump docker/build-push-action from 5.4.0 to 7.4.0 ([#2](https://github.com/LautaroBlasco23/life-tracker/issues/2)) ([9d3b7f2](https://github.com/LautaroBlasco23/life-tracker/commit/9d3b7f2e4f8bbae180b0c557a20dcb4096c2d58c))
* **deps:** bump docker/setup-buildx-action from 3.12.0 to 4.4.1 ([#6](https://github.com/LautaroBlasco23/life-tracker/issues/6)) ([021f42f](https://github.com/LautaroBlasco23/life-tracker/commit/021f42fe669595b83b582574f28359e65bdcb40b))
* **deps:** bump golang from 1.26-alpine to 1.27-alpine in /backend ([#8](https://github.com/LautaroBlasco23/life-tracker/issues/8)) ([7d88e58](https://github.com/LautaroBlasco23/life-tracker/commit/7d88e582b0bef88fa0442569582c634b88a7494e))
* **deps:** bump tailwind-merge from 2.6.0 to 3.7.0 in /frontend ([#19](https://github.com/LautaroBlasco23/life-tracker/issues/19)) ([c3d95fa](https://github.com/LautaroBlasco23/life-tracker/commit/c3d95fa2657d7827d3d7aa9f8cf05d52eecbbb92))
* **deps:** bump the go-minor-patch group across 1 directory with 13 updates ([#14](https://github.com/LautaroBlasco23/life-tracker/issues/14)) ([91052b1](https://github.com/LautaroBlasco23/life-tracker/commit/91052b130ef34c0f77806b4021c4ed70e9793511))
* **frontend:** bump prettier to 3.9.10 and reformat flagged files ([#36](https://github.com/LautaroBlasco23/life-tracker/issues/36)) ([06ee9c2](https://github.com/LautaroBlasco23/life-tracker/commit/06ee9c284e2786d4c21559bc0cd8483d471d967b))

## [1.1.2](https://github.com/LautaroBlasco23/life-tracker/compare/v1.1.1...v1.1.2) (2026-10-14)


### Miscellaneous Chores

* **frontend:** remove stale pnpm-lock.yaml failing prettier CI ([#33](https://github.com/LautaroBlasco23/life-tracker/issues/33)) ([cb64863](https://github.com/LautaroBlasco23/life-tracker/commit/cb648634f139d8a43edf69a55088e974a7c088b3))

## [1.1.1](https://github.com/LautaroBlasco23/life-tracker/compare/v1.1.0...v1.1.1) (2026-10-14)


### Code Refactoring

* deploy via root docker-compose.yml, remove infra/ and AWS-floci path ([#26](https://github.com/LautaroBlasco23/life-tracker/issues/26)) ([2306478](https://github.com/LautaroBlasco23/life-tracker/commit/2306478eec186cef5aab829741621568d819fd89))

## [1.1.0](https://github.com/LautaroBlasco23/life-tracker/compare/v1.0.0...v1.1.0) (2026-10-13)


### Features

* **notes:** add note groups with drag-and-drop ordering ([#20](https://github.com/LautaroBlasco23/life-tracker/issues/20)) ([0d20928](https://github.com/LautaroBlasco23/life-tracker/commit/0d20928e24710ddddcadb116183f26a1fdfc4bf9))
* **reminders:** single-section list, whole-day default window and date-aware filtering ([2e86673](https://github.com/LautaroBlasco23/life-tracker/commit/2e866734983a6da66b1434afa7810bc5380f193f))
* **security:** revocable sessions, rate limiting and endpoint hardening ([b23c0c6](https://github.com/LautaroBlasco23/life-tracker/commit/b23c0c6673fd7b2ad1632bc1e4a05ec85bffb48b))


### Bug Fixes

* **activities:** show completed reminders only on their due day with completion time ([70679dc](https://github.com/LautaroBlasco23/life-tracker/commit/70679dcb3407e3c6f48c4df30ad96b64c1763067))
* **security:** harden network exposure, secrets handling, and CI supply chain ([#24](https://github.com/LautaroBlasco23/life-tracker/issues/24)) ([70142f2](https://github.com/LautaroBlasco23/life-tracker/commit/70142f24710796a1e3c44729619ba230aacc52dd))


### Documentation

* add test improvement plan log ([e89e987](https://github.com/LautaroBlasco23/life-tracker/commit/e89e987763f6933f5bf41c73808e81e12fb76b14))
* update AGENTS.md with current repo layout and conventions ([f8343dd](https://github.com/LautaroBlasco23/life-tracker/commit/f8343dd2511647fbcf2c456ae8d5901744bd02b8))
