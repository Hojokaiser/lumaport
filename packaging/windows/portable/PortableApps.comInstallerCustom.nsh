; LumaPort's addition to the PortableApps.com Installer: gets UxPlay if its component is ticked.
; tools/make-paf.py defines the UXPLAY_... values from src/parts.rs.
; If anything fails, LumaPort is installed anyway and offers the download itself.
!macro CustomCodePostInstall
	SectionGetFlags ${OPTIONALSECTIONIDX} $0
	IntOp $0 $0 & ${SF_SELECTED}
	${If} $0 = ${SF_SELECTED}
	${AndIfNot} ${FileExists} "$INSTDIR\App\LumaPort\${UXPLAY_FOLDER}\bin\uxplay.exe"
		SetDetailsPrint both
		DetailPrint "Downloading UxPlay (about 80 MB). This can take a few minutes..."
		; Windows' own curl, the 64-bit one: this installer is a 32-bit program. Unlike the installer's own
		; download, it leaves nothing in Windows' browser cache. -q: without the user's curl settings.
		nsExec::Exec `"$WINDIR\Sysnative\curl.exe" -q --fail --silent --location --proto =https --proto-redir =https --retry 2 --connect-timeout 20 --output "$PLUGINSDIR\uxplay.zip" "${UXPLAY_URL}"`
		Pop $1
		${If} $1 == "0"
			filecheck::calcFileHash "$PLUGINSDIR\uxplay.zip" sha256
			Pop $R0
			${If} $R0 == "${UXPLAY_SHA256}"
				DetailPrint "Unpacking UxPlay..."
				RMDir /r "$INSTDIR\App\LumaPort\uxplay-new"
				CreateDirectory "$INSTDIR\App\LumaPort\uxplay-new"
				nsExec::Exec `"$WINDIR\Sysnative\tar.exe" -xf "$PLUGINSDIR\uxplay.zip" -C "$INSTDIR\App\LumaPort\uxplay-new"`
				Pop $1
				${If} $1 == "0"
				${AndIf} ${FileExists} "$INSTDIR\App\LumaPort\uxplay-new\bin\uxplay.exe"
					FileOpen $2 "$INSTDIR\App\LumaPort\uxplay-new\${UXPLAY_TAG_FILE}" w
					FileWrite $2 "${UXPLAY_TESTED}"
					FileClose $2
					Rename "$INSTDIR\App\LumaPort\uxplay-new" "$INSTDIR\App\LumaPort\${UXPLAY_FOLDER}"
				${EndIf}
				RMDir /r "$INSTDIR\App\LumaPort\uxplay-new"
			${Else}
				DetailPrint "The downloaded file isn't the expected one, so it isn't used."
			${EndIf}
		${EndIf}
		Delete "$PLUGINSDIR\uxplay.zip"
		${IfNot} ${FileExists} "$INSTDIR\App\LumaPort\${UXPLAY_FOLDER}\bin\uxplay.exe"
			MessageBox MB_OK|MB_ICONINFORMATION "UxPlay couldn't be downloaded. LumaPort itself is installed and will offer the download when you start it." /SD IDOK
		${EndIf}
		ClearErrors
		SetDetailsPrint listonly
	${EndIf}
!macroend
