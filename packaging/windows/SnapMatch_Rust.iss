#define AppName "SnapMatch (Rust)"
#define Publisher "WETQV Development"
#define Repo "https://github.com/WETQV/SnapMatch"
#ifndef BinaryDir
  #error Pass /DBinaryDir=<directory containing snapmatch.exe and snapmatch-calc-mcp.exe>
#endif
#ifndef WebViewBootstrapper
  #error Pass /DWebViewBootstrapper=<MicrosoftEdgeWebview2Setup.exe>
#endif
#ifndef AppVersionNumber
  #define AppVersionNumber "2.0.0"
#endif

[Setup]
; A separate identity keeps the Python installer and uninstaller available for rollback.
AppId={{1F5E646C-A90A-4C5A-B6FD-A261CA348C43}
AppName={#AppName}
AppVersion={#AppVersionNumber}
AppVerName={#AppName}
AppPublisher={#Publisher}
AppPublisherURL={#Repo}
AppSupportURL={#Repo}/issues
AppUpdatesURL={#Repo}/releases/latest
DefaultDirName={autopf}\SnapMatch Rust
DisableProgramGroupPage=yes
DisableWelcomePage=no
PrivilegesRequired=lowest
MinVersion=10.0.17763
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\snapmatch.exe
LicenseFile=..\..\LICENSE
SetupIconFile=..\..\assets\icon3.ico
OutputBaseFilename=SnapMatch_Setup_Rust_x64
WizardStyle=modern windows11 dynamic
WizardImageBackColor=white
WizardImageBackColorDynamicDark=#0F1117
WizardImageFile=wizard_164.png,wizard_246.png,wizard_328.png
WizardImageFileDynamicDark=wizard_164_dark.png,wizard_246_dark.png,wizard_328_dark.png
WizardSmallImageFile=wizard_small_55.png,wizard_small_82.png,wizard_small_110.png
WizardSmallImageFileDynamicDark=wizard_small_55_dark.png,wizard_small_82_dark.png,wizard_small_110_dark.png
VersionInfoVersion={#AppVersionNumber}
Compression=lzma2/ultra64
SolidCompression=yes

[Languages]
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#BinaryDir}\snapmatch.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinaryDir}\snapmatch-calc-mcp.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#WebViewBootstrapper}"; DestName: "MicrosoftEdgeWebview2Setup.exe"; Flags: dontcopy

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\snapmatch.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\snapmatch.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\snapmatch.exe"; WorkingDir: "{app}"; Description: "{cm:LaunchSnapMatch}"; Flags: nowait postinstall skipifsilent

[Messages]
russian.WelcomeLabel1=Установка SnapMatch на Rust
russian.WelcomeLabel2=Если вы переходите с прежнего SnapMatch, остановите бота и закройте старое приложение. Мастер установит новую программу отдельно и не будет удалять настройки и историю.%n%nЕсли WebView2 ещё не установлен, потребуется интернет.
english.WelcomeLabel1=Install SnapMatch on Rust
english.WelcomeLabel2=If you are upgrading from the previous SnapMatch, stop the bot and close the old app. Setup installs the new app separately and does not remove your settings or history.%n%nAn internet connection is needed if WebView2 is not already installed.

[CustomMessages]
russian.LaunchSnapMatch=Запустить SnapMatch
english.LaunchSnapMatch=Launch SnapMatch
russian.WebViewError=Не удалось установить Microsoft Edge WebView2. Проверьте подключение к интернету или установите WebView2 Runtime вручную с сайта Microsoft, затем повторите установку SnapMatch.
english.WebViewError=Microsoft Edge WebView2 could not be installed. Check your internet connection or install the WebView2 Runtime from Microsoft, then run SnapMatch Setup again.

[Code]
const
  WebViewKey = 'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';

function HasWebViewInHive(Root: Integer): Boolean;
var
  Version: String;
begin
  Result := RegQueryStringValue(Root, WebViewKey, 'pv', Version) and
    (Version <> '') and (Version <> '0.0.0.0');
end;

function HasWebView(): Boolean;
begin
  Result := HasWebViewInHive(HKLM32) or HasWebViewInHive(HKCU32);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  Result := '';
  if HasWebView() then Exit;
  ExtractTemporaryFile('MicrosoftEdgeWebview2Setup.exe');
  if not Exec(ExpandConstant('{tmp}\MicrosoftEdgeWebview2Setup.exe'), '/silent /install',
    '', SW_HIDE, ewWaitUntilTerminated, ResultCode) or (ResultCode <> 0) or not HasWebView() then
    Result := CustomMessage('WebViewError');
end;
