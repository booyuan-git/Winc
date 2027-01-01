# Winc PDF reading modes · Test report

[Visual report, nine pages](Comparison.pdf) · [Sample document](Coast.pdf) · [Original screenshots](screenshots/)

Tested against [upstream 7344c3eeb](https://github.com/DEEIX-AI/Winc/commit/7344c3eeb46805e6defd7809c4697da1e8257431) and [candidate 60f214554](https://github.com/booyuan-git/Winc/commit/60f2145542bdf1ec43433199cd93228afb4373f5). Both report version 0.4.408. The sample has eight pages, nested bookmarks and a landscape diagram on page 4.

## Results

| Environment | Method | Observed result |
| --- | --- | --- |
| macOS 15.7.7 arm64, Tart | Native builds, interactive | [Thumbnails](screenshots/macos-before.png) and [chapters with facing pages](screenshots/macos-after.png) show the same starting page. |
| Ubuntu 24.04.5 arm64, UTM | Native builds, X11 and Poppler | [Before](screenshots/linux-before.png) and [after](screenshots/linux-after.png). [A narrow pane](screenshots/linux-narrow.png) falls back to one page. Widening restores [two pages and the Chinese tooltip](screenshots/linux-zh.png). |
| Windows Server 2022 x64 | [Automated native window capture](https://github.com/booyuan-git/Winc/actions/runs/53094998155) | [Before](screenshots/windows-before.png) and [after](screenshots/windows-after.png) use saved view settings. The PDF test subset passed on both builds, 3 baseline and 10 candidate tests, each including one temporary capture test. |
| Windows 11 Pro 26300.9457 ARM64, QEMU/HVF | Interactive, x64 emulation | The same candidate executable passed the navigation, layout and reopening checks below. |

## Reproduce the Windows 11 checks

1. Open Coast.pdf and click the [second thumbnail](screenshots/win11-pr-pages.png). Choose Chapters, fit to page, two-page layout and paged mode. [The headland and Tide pools](screenshots/win11-pr-spread.png) appear side by side.
2. Press Right. [Page 4](screenshots/win11-pr-wide.png) occupies its own row. Press Right again and hide the panel. [Pages 5 and 6](screenshots/win11-pr-hidden.png) remain visible.
3. Restore the panel and select Last light. Switch to single-page fit to width and use Page Down. The [last footer](screenshots/win11-pr-footer.png) remains visible [after quitting and reopening](screenshots/win11-pr-reopen.png).

## Automated checks and limits

On macOS, formatting, strict Clippy and documentation builds passed. The full suite passed 1,876 tests with 18 ignored and no failures. The linker issued a nonfatal warning about the size of the test binary's unwind information. All 13 standard benchmark checks passed. Median startup ranged from 86.5 to 89.9 ms and idle physical memory from 36 to 41 MB. These benchmarks cover general editor performance. PDF-specific timing and Intel macOS were not tested.

The Windows comparison job built the candidate, reverted the application changes and rebuilt the baseline. It disabled optimization and LTO for both builds. The Windows 11 portable executable matched the candidate hash below. The temporary capture harness is outside the PR.

    Fixture SHA256 002B3EAD12299A86AB7375B9EAD4BCD0B9EE775A48FFFFD8549780FBC5B487E5
    Microsoft Windows NT 10.0.20348.0
    after SHA256 EE491844D1DDCBE4C2EAEBE5ED443F00D40FD1A4C25C20D14FF25140C7E41E66
    before SHA256 12C69B3B9EB2E77462132CC14E1BEDBB405B0B32CE9B7D0D22FCCCD78C6E62E5
