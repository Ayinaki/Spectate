# Spectate backlog

The open work, in the order it should be done, with the cause in the code and the test that would prove a fix.

## The items that need his eyes

These have no cause to fix. The code path exists and the result is unknown until it runs, so each one is a check rather than a change. The steps are already written.

- The eight hand checks in `docs/HAND_CHECK_0_1_19.md`: a seek while live and a quality switch while rewound, the step buttons, a long live pause then Live, an ad break with the proxy on, a reply quote, the chat error row, the failure line in fullscreen, and the rail handle.
- The grey screen questions in `docs/PLAN_GRAY_SCREEN_2026-12-12.md`, which that page lists as unsettled without a run, with a suggested order that starts with no product change.
- The five lines the changelog records as unverified: a pairing login, the login card keyboard, Copy diagnostics, F1 over a live stream, and a panic in a release build.
- The status lines in `docs/PLAN.md`: chat sending and its local echo, the 20 sends in 30 seconds, the pairing login against a real account, and the three-channel run, monitor movement and token-expiry recovery.

**Test:** each check is its own test. Record the result in the document that holds the steps, and open an item here for anything that fails.
