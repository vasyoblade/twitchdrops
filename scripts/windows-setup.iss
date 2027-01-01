; Installs Drops for the current user. The app replaces its own EXE when it updates,
; so it must live in a folder that needs no administrator rights.
; Put the built app into dist\Drops.exe, then run: iscc scripts\windows-setup.iss

#define Exe SourcePath + "..\dist\Drops.exe"
#define Version GetStringFileInfo(Exe, "ProductVersion")

[Setup]
AppId={{EB0B0521-BD35-4AB2-97E7-3C4E5121231E}
AppName=Drops
AppVerName=Drops {#Version}
; There is no AppVersion on purpose. Windows would keep showing it after the app updates itself.
UninstallDisplayName=Drops
UninstallDisplayIcon={app}\Drops.exe
VersionInfoVersion={#Version}
VersionInfoProductTextVersion={#Version}
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
MinVersion=10.0
DefaultDirName={userpf}\Drops
DisableProgramGroupPage=yes
DisableReadyPage=yes
OutputDir=..\dist
OutputBaseFilename=Drops-Setup
SetupIconFile=..\assets\drops.ico
WizardStyle=modern dark hidebevels
WizardBackColor=#17171e
WizardImageFile=..\assets\setup.png
WizardSmallImageFile=..\assets\drops.png
WizardSmallImageBackColor=none

[Languages]
Name: ru; MessagesFile: compiler:Languages\Russian.isl

[Messages]
WizardSelectTasks=Ярлыки
SelectTasksDesc=Drops появится в меню «Пуск».
SelectTasksLabel2=Если нужен ещё один ярлык, отметьте его и нажмите «Установить».

[Tasks]
Name: desktop; Description: {cm:CreateDesktopIcon}; Flags: unchecked

[Files]
; By the version in the EXE, an old installer keeps a newer app and the same version is repaired.
Source: {#Exe}; DestDir: {app}; Flags: replacesameversion

[Icons]
Name: {userprograms}\Drops; Filename: {app}\Drops.exe
Name: {userdesktop}\Drops; Filename: {app}\Drops.exe; Tasks: desktop

[Run]
Filename: {app}\Drops.exe; Description: {cm:LaunchProgram,Drops}; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Left behind if an update was interrupted.
Type: filesandordirs; Name: {app}\.drops-update-*

[Code]
function LockFile(Handle: Integer; OffsetLow, OffsetHigh, SizeLow, SizeHigh: Cardinal): BOOL;
  external 'LockFile@kernel32.dll stdcall';

// Any copy of Drops, installed or portable, keeps this file locked while it is open.
function DropsIsOpen: Boolean;
var
  Profile: TFileStream;
begin
  Result := False;
  try
    Profile := TFileStream.Create(ExpandConstant('{localappdata}\drops\session.lock'),
      fmOpenReadWrite or fmShareDenyNone);
    Result := not LockFile(Profile.Handle, 0, 0, 1, 0);
    Profile.Free;
  except
    // Drops has never been opened by this user.
  end;
end;

function AskToCloseDrops(Message: TSetupMessageID): Boolean;
begin
  Result := True;
  while Result and DropsIsOpen do
    Result := SuppressibleMsgBox(FmtMessage(SetupMessage(Message), ['Drops']),
      mbError, MB_OKCANCEL, IDCANCEL) = IDOK;
end;

function InitializeSetup: Boolean;
begin
  Result := AskToCloseDrops(msgSetupAppRunningError);
end;

function InitializeUninstall: Boolean;
begin
  Result := AskToCloseDrops(msgUninstallAppRunningError);
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  // Without the summary page this is the last one before the installation.
  if CurPageID = wpSelectTasks then
    WizardForm.NextButton.Caption := SetupMessage(msgButtonInstall);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Data, Startup, RunKey: String;
begin
  // Keep a portable copy's startup preference if it points elsewhere.
  RunKey := 'Software\Microsoft\Windows\CurrentVersion\Run';
  if (CurUninstallStep = usPostUninstall) and
    RegQueryStringValue(HKCU, RunKey, 'TwitchDrops', Startup) and
    (CompareText(Startup, ExpandConstant('"{app}\Drops.exe" --background')) = 0) then
    RegDeleteValue(HKCU, RunKey, 'TwitchDrops');
  Data := ExpandConstant('{localappdata}\drops');
  if (CurUninstallStep = usPostUninstall) and DirExists(Data) and
    (SuppressibleTaskDialogMsgBox('Оставить вход в Twitch и список игр?',
      'Они пригодятся, если вы снова установите Drops.', mbConfirmation,
      MB_YESNO, ['Оставить', 'Удалить'], 0, IDYES) = IDNO) then
    DelTree(Data, True, True, True);
end;
