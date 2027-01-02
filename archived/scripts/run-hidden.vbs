Option Explicit
If WScript.Arguments.Count < 1 Then WScript.Quit 1
Dim shell, cmd, i, arg
cmd = ""
For i = 0 To WScript.Arguments.Count - 1
  arg = WScript.Arguments(i)
  If i > 0 Then cmd = cmd & " "
  If InStr(arg, " ") > 0 Or InStr(arg, vbTab) > 0 Or arg = "" Then
    cmd = cmd & """" & Replace(arg, """", """""") & """"
  Else
    cmd = cmd & arg
  End If
Next
Set shell = CreateObject("WScript.Shell")
WScript.Quit shell.Run(cmd, 0, True)
