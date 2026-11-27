' Launch audcore-midi-control.
'
' Resolves its own folder from WScript.ScriptFullName, so the folder can be
' moved anywhere -- never hardcode an absolute path here.
'
' NOTE: keep this file ASCII-only. VBScript reads it in the system ANSI
' codepage, and non-ASCII bytes inside comments can swallow the line breaks
' and merge the next code line into the comment.

Set fso = CreateObject("Scripting.FileSystemObject")
Set sh  = CreateObject("WScript.Shell")

folder = fso.GetParentFolderName(WScript.ScriptFullName)
exe    = folder & "\dist\audcore-midi-control.exe"

If Not fso.FileExists(exe) Then
    MsgBox "audcore-midi-control.exe not found:" & vbCrLf & exe & vbCrLf & _
           "Run build.ps1 first.", 16, "audcore-midi-control"
    WScript.Quit 1
End If

sh.CurrentDirectory = folder & "\dist"
sh.Run """" & exe & """", 1, False
