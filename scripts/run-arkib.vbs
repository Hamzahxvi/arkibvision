Option Explicit
Dim shell, fso, scriptDir, repoRoot, exePath, logDir, logFile, cmd, rc
Set fso = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("WScript.Shell")

scriptDir = fso.GetParentFolderName(WScript.ScriptFullName)
repoRoot = fso.GetParentFolderName(scriptDir)
exePath = fso.BuildPath(repoRoot, "target\release\arkib-server.exe")
logDir = fso.BuildPath(repoRoot, "logs")
logFile = fso.BuildPath(logDir, "arkib-server.log")

If Not fso.FolderExists(logDir) Then
    fso.CreateFolder(logDir)
End If

shell.CurrentDirectory = repoRoot
shell.Environment("Process")("ARKIB_STRICT_FACE_MODEL") = "true"

Dim ts
Set ts = fso.OpenTextFile(logFile, 8, True)
ts.WriteLine "[" & Now & "] Starting arkib-server.exe via wscript.exe (no console)"
ts.Close

cmd = "cmd.exe /d /c """"" & exePath & """ >> """ & logFile & """ 2>&1"""
rc = shell.Run(cmd, 0, True)

Set ts = fso.OpenTextFile(logFile, 8, True)
ts.WriteLine "[" & Now & "] arkib-server.exe exited with code " & rc
ts.Close

WScript.Quit rc
