# 09 — References

Checked for this blueprint on **4 December 2026**. Recheck release status before implementation because Windows App SDK and .NET servicing move independently.

## Microsoft platform and support

- Windows developer “What’s new” (latest SDK and WinUI releases):  
  https://learn.microsoft.com/en-us/windows/apps/whats-new/whats-new-for-developers
- Windows App SDK release channels and servicing lifecycle:  
  https://learn.microsoft.com/en-us/windows/apps/windows-app-sdk/release-channels
- Windows App SDK downloads:  
  https://learn.microsoft.com/en-us/windows/apps/windows-app-sdk/downloads
- .NET support policy:  
  https://dotnet.microsoft.com/en-us/platform/support/policy
- Windows 11 release information:  
  https://learn.microsoft.com/en-us/windows/release-health/windows11-release-information
- Windows 11 Home and Pro lifecycle:  
  https://learn.microsoft.com/en-us/lifecycle/products/windows-11-home-and-pro
- Windows App SDK deployment overview:  
  https://learn.microsoft.com/en-us/windows/apps/windows-app-sdk/deployment-overview
- MSIX packaging:  
  https://learn.microsoft.com/en-us/windows/msix/overview
- Windows shell notification icons:  
  https://learn.microsoft.com/en-us/windows/win32/shell/notification-area
- `GlobalMemoryStatusEx`:  
  https://learn.microsoft.com/en-us/windows/win32/api/sysinfoapi/nf-sysinfoapi-globalmemorystatusex
- `GetPerformanceInfo`:  
  https://learn.microsoft.com/en-us/windows/win32/api/psapi/nf-psapi-getperformanceinfo
- `EmptyWorkingSet`:  
  https://learn.microsoft.com/en-us/windows/win32/api/psapi/nf-psapi-emptyworkingset

## Original project

- Repository: https://github.com/IgorMundstein/WinMemoryCleaner
- README: https://github.com/IgorMundstein/WinMemoryCleaner#readme
- Licence: https://github.com/IgorMundstein/WinMemoryCleaner/blob/main/LICENSE

## Issues reviewed

- #183: https://github.com/IgorMundstein/WinMemoryCleaner/issues/183
- #190: https://github.com/IgorMundstein/WinMemoryCleaner/issues/190
- #192: https://github.com/IgorMundstein/WinMemoryCleaner/issues/192
- #211: https://github.com/IgorMundstein/WinMemoryCleaner/issues/211

## Pull requests / patch candidates

- #184: https://github.com/IgorMundstein/WinMemoryCleaner/pull/184
- #195: https://github.com/IgorMundstein/WinMemoryCleaner/pull/195
- #204: https://github.com/IgorMundstein/WinMemoryCleaner/pull/204
- #212: https://github.com/IgorMundstein/WinMemoryCleaner/pull/212
- #203: https://github.com/IgorMundstein/WinMemoryCleaner/pull/203

## Forks reviewed

- Enhanced: https://github.com/Pulok-Akibuzzaman/WinMemoryCleanerEnhanced
- Community: https://github.com/shabhui/WinMemoryCleaner-Community

## Version facts used

- Microsoft lists Windows App SDK 2.7.0 as the latest stable release as of 2 December 2026; its stable-channel page lists release date 17 November 2026.
- .NET 11 released 10 November 2026 and is Standard Term Support. .NET 10 is Long Term Support. The currently listed end-of-support date for both is 14 November 2028.
- Windows 11 26H2 is current General Availability Channel; Windows 11 25H2 remains a supported consumer release. Windows 11 24H2 Home/Pro support ended 13 October 2026.

These facts support the initial technology choices, not a promise that every dependency has already been tested against .NET 11. The mandatory compatibility spike remains a release-blocking task.
