@echo off
chcp 65001 >nul
setlocal EnableExtensions
title FXQE 2.3.1
set "ROOT=%~dp0"
cd /d "%ROOT%"
set "EXE=%ROOT%FXQE.exe"
if not exist "%EXE%" (
  echo [FXQE] 找不到 FXQE.exe，请确认本文件与 FXQE.exe 在同一目录。
  pause
  exit /b 1
)
if exist "%ROOT%easytier\easytier-core.exe" set "FXQE_ET_BIN=%ROOT%easytier\easytier-core.exe"

rem 带参数直接调用：子命令原样透传；以 - 开头的参数自动补 run
if not "%~1"=="" goto :args
goto :menu

:args
if /i "%~1"=="menu" goto :menu
if /i "%~1"=="/menu" goto :menu
if /i "%~1"=="gui" goto :do_gui
rem 是否是内置子命令（直接透传）
set "FIRST=%~1"
for %%C in (init id et rendezvous punch listen-punch run serve sync send contacts unread search delete-one export emoji backup restore retry rank clean logs pin mute block draft ttl clear forward html nodes heal key conflicts order edit status revoke group ui call open invite doc wipe revoke-msg send-file remote rustdesk version help) do (
  if /i "%FIRST%"=="%%C" goto :passthrough
)
rem 以选项开头（如 --web / --port 9000）则视为 run 的参数
echo %FIRST% | findstr /b "\-" >nul && goto :run_opts
:passthrough
"%EXE%" %*
set "RC=%ERRORLEVEL%"
goto :end

:run_opts
"%EXE%" run %*
set "RC=%ERRORLEVEL%"
goto :end

:do_gui
"%EXE%" run
set "RC=%ERRORLEVEL%"
goto :end

:menu
cls
echo ============================================================
echo   FXQE 2.3.1 启动器（纯 .cmd，所有功能都能在这里用）
echo   数据目录：便携模式自动使用 exe 同目录 data\
echo   当前 FXQE_HOME=%FXQE_HOME%
echo ============================================================
echo   [启动]
echo    1. 启动应用（Win32 原生 QQ 风格窗口，默认）
echo    2. 仅启动网页版（用默认浏览器打开，不弹原生窗口）
echo    3. 启动应用并启用内置 EasyTier 自定义组网
echo    4. 启动网页版并启用内置 EasyTier 自定义组网
echo    5. 使用初装向导配置 EasyTier 后再启动 GUI（run --et --et-setup）
echo   [EasyTier]
echo    6. 交互式配置 EasyTier 参数并保存到 easytier.toml
echo    7. 探测全部公共 EasyTier 节点连通性
echo    8. 立即体检/自动剔除失效节点（heal）
echo    9. 更新内置 EasyTier 核心（--force）
echo   10. 生成 EasyTier 配置（et config）
echo   [账号与好友]
echo   11. 查看本机节点 ID / 公钥
echo   12. 初始化或重新生成身份（init）
echo   13. 生成一次性加好友邀请码（需先启动服务）
echo   14. 与好友 ip:port 上线同步（sync）
echo   15. 查看联系人列表
echo   16. 查看状态 / 统计 / 未读 / 冲突记录
echo   [数据与运维]
echo   17. 节点清单管理（添加/删除/模板/导入导出）
echo   18. 备份 / 恢复 / 导出加密私钥
echo   19. 导出内嵌 HTML 使用说明到数据目录
echo   20. 打开数据目录
echo   21. 导出日志 / HTML 会话记录
echo   22. 紧急销毁本地数据（wipe --yes）
echo   [其它]
echo   23. 自定义启动参数（可改端口/--home 实现一机多实例等）
echo   24. 输入任意完整命令 / 子命令（覆盖全部 CLI 功能）
echo   25. 查看版本
echo   26. 查看完整命令帮助
echo   27. 重新打开 Win32 原生 QQ 风格窗口
echo   28. 虚拟局域网启动（Win32 原生 QQ 窗口 + 内置 EasyTier，本机网络）
echo   29. 仅网页版虚拟局域网启动（run --web --public）
echo   30. 打开 RustDesk 远程（固定默认 · 全屏）
echo    0. 退出
echo ============================================================
set "CH="
set /p "CH=请输入编号后回车: "
if "%CH%"=="1" goto :m_gui
if "%CH%"=="2" goto :m_web
if "%CH%"=="3" goto :m_gui_et
if "%CH%"=="4" goto :m_web_et
if "%CH%"=="5" goto :m_et_setup_run
if "%CH%"=="6" goto :m_et_setup
if "%CH%"=="7" goto :m_et_probe
if "%CH%"=="8" goto :m_heal
if "%CH%"=="9" goto :m_et_update
if "%CH%"=="10" goto :m_et_config
if "%CH%"=="11" goto :m_id
if "%CH%"=="12" goto :m_init
if "%CH%"=="13" goto :m_invite
if "%CH%"=="14" goto :m_sync
if "%CH%"=="15" goto :m_contacts
if "%CH%"=="16" goto :m_status
if "%CH%"=="17" goto :m_nodes
if "%CH%"=="18" goto :m_backup
if "%CH%"=="19" goto :m_doc
if "%CH%"=="20" goto :m_opendata
if "%CH%"=="21" goto :m_export
if "%CH%"=="22" goto :m_wipe
if "%CH%"=="23" goto :m_customrun
if "%CH%"=="24" goto :m_cmd
if "%CH%"=="25" goto :m_ver
if "%CH%"=="26" goto :m_help
if "%CH%"=="27" goto :m_gui
if "%CH%"=="28" goto :m_public
if "%CH%"=="29" goto :m_public_web
if "%CH%"=="30" goto :m_rustdesk
if "%CH%"=="0" exit /b 0
echo 无效编号
pause
goto :menu

:m_public
"%EXE%" run --public --bin "%FXQE_ET_BIN%"
goto :after

:m_public_web
"%EXE%" run --web --public --bin "%FXQE_ET_BIN%"
goto :after

:m_rustdesk
if exist "%ROOT%rustdesk\rustdesk.exe" (
  "%EXE%" rustdesk --home "%FXQE_HOME%"
) else (
  echo 未找到内置 RustDesk：%ROOT%rustdesk\rustdesk.exe
  pause
)
goto :after

:m_gui
"%EXE%" run
goto :after

:m_web
"%EXE%" run --web
goto :after

:m_gui_et
"%EXE%" run --et --bin "%FXQE_ET_BIN%"
goto :after

:m_web_et
"%EXE%" run --web --et --bin "%FXQE_ET_BIN%"
goto :after

:m_et_setup_run
"%EXE%" run --et --et-setup
goto :after

:m_et_setup
"%EXE%" et setup
goto :after

:m_et_probe
"%EXE%" et probe
goto :after

:m_heal
"%EXE%" heal
goto :after

:m_et_update
"%EXE%" et update --force
goto :after

:m_et_config
"%EXE%" et config
goto :after

:m_id
call :needpw
if not defined FXQE_PASSWORD goto :after
"%EXE%" id --password "%FXQE_PASSWORD%"
goto :after

:m_init
set "NICK="
set /p "NICK=昵称（可留空回车）: "
"%EXE%" init %NICK: =%
goto :after

:m_invite
"%EXE%" invite
goto :after

:m_sync
call :needpw
if not defined FXQE_PASSWORD goto :after
set "ADDR="
set /p "ADDR=对方地址 ip:端口: "
"%EXE%" sync --password "%FXQE_PASSWORD%" --addr "%ADDR%"
goto :after

:m_contacts
"%EXE%" contacts
goto :after

:m_status
call :needpw
if not defined FXQE_PASSWORD goto :after
echo --- status ---
"%EXE%" status --password "%FXQE_PASSWORD%"
echo --- stats ---
"%EXE%" stats
echo --- unread ---
"%EXE%" unread
echo --- conflicts ---
"%EXE%" conflicts
goto :after

:m_nodes
"%EXE%" nodes list
echo.
echo 可输入下一步：add / rm / template / paste / relay / enable / probe / validate / export / import / reset
set "NACT="
set /p "NACT=输入节点子命令（留空返回菜单）: "
if "%NACT%"=="" goto :menu
"%EXE%" nodes %NACT%
goto :after

:m_backup
echo  1) 导出加密备份（backup）
echo  2) 从备份恢复（restore）
echo  3) 导出加密私钥（key export）
echo  4) 查看私钥备份指纹（key inspect）
echo  5) 导入私钥恢复身份（key import）
echo  0) 返回
set "BC="
set /p "BC=请选择: "
if "%BC%"=="1" (
  set "OUT="
  set /p "OUT=备份输出文件（如 backup.fxqe）: "
  call :needpw
  "%EXE%" backup --password "%FXQE_PASSWORD%" --out "%OUT%"
) else if "%BC%"=="2" (
  set "BF="
  set /p "BF=备份文件路径: "
  call :needpw
  "%EXE%" restore --file "%BF%" --password "%FXQE_PASSWORD%"
) else if "%BC%"=="3" (
  set "KF="
  set /p "KF=私钥备份输出文件（如 me.qkey）: "
  call :needpw
  "%EXE%" key export --file "%KF%" --password "%FXQE_PASSWORD%"
) else if "%BC%"=="4" (
  set "KF2="
  set /p "KF2=私钥备份文件: "
  "%EXE%" key inspect --file "%KF2%"
) else if "%BC%"=="5" (
  set "KF3="
  set "NP="
  set /p "KF3=私钥备份文件: "
  call :needpw
  set /p "NP=新密码: "
  "%EXE%" key import --file "%KF3%" --password "%FXQE_PASSWORD%" --new-password "%NP%"
)
goto :after

:m_doc
"%EXE%" doc
goto :after

:m_opendata
if defined FXQE_HOME (start "" "%FXQE_HOME%") else (start "" "%ROOT%data")
goto :menu

:m_export
echo  1) 导出日志（logs export）
echo  2) 导出会话为 HTML（html --conv 会话ID）
echo  0) 返回
set "EC="
set /p "EC=请选择: "
if "%EC%"=="1" "%EXE%" logs export
if "%EC%"=="2" (
  set "CONV="
  set /p "CONV=会话 ID（好友 peer_id 或群 g-xxx）: "
  "%EXE%" html --conv "%CONV%"
)
goto :after

:m_wipe
echo 警告：wipe 会销毁本机身份密钥、数据库、EasyTier 配置等全部本地数据，不可恢复！
set "YN="
set /p "YN=确认请输入 YES: "
if /i "%YN%"=="YES" "%EXE%" wipe --yes
goto :after

:m_customrun
echo 常用：--web 仅网页版；--port 8738 --listen 12001 改端口；--home D:\fxqe2 多开实例；--name 昵称；--rendezvous host:12490；--et 组网；--no-open 不开界面
set "RARGS="
set /p "RARGS=要传给 run 的参数（直接回车使用默认）: "
"%EXE%" run %RARGS%
goto :after

:m_cmd
echo 直接输入 FXQE 的完整参数（例如：et probe / nodes list / run --web --port 8800）
set "FULL="
set /p "FULL=命令: "
if not "%FULL%"=="" "%EXE%" %FULL%
goto :after

:m_ver
"%EXE%" version
goto :after

:m_help
"%EXE%" help
goto :after

:needpw
if defined FXQE_PASSWORD goto :eof
set /p "FXQE_PASSWORD=请输入启动口令（仅本次会话有效）: "
goto :eof

:after
echo.
echo [FXQE] 命令已结束（退出码 %ERRORLEVEL%）。
pause
set "FXQE_PASSWORD="
goto :menu

:end
if not "%RC%"=="0" echo [FXQE] 退出码 %RC%
exit /b %RC%
