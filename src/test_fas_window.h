#ifndef TEST_FAS_WINDOW_H
#define TEST_FAS_WINDOW_H
#include "fas_window.h"

/* 全部使用自造身份和分辨率。每次重放独立拷贝，避免就地分行干扰下一项。 */
#define FWT_WIN "Window{a3 u0 dev.arc/dev.arc.Draw}"
#define FWT_APP "ActivityRecord{b2 u0 dev.arc/.Draw t71}"
#define FWT_D "Display: mDisplayId=0\nmCurrentFocus=" FWT_WIN "\nmFocusedApp=" FWT_APP "\n" \
              "mTopFullscreenOpaqueWindowState=" FWT_WIN "\nmAwake=true mScreenOnFully=true\n"
#define FWT_V "  Window #0 " FWT_WIN ":\n    mDisplayId=0 mSession=Session{fa 765:u0a42}\n" \
              "    mOwnerUid=10042 package=dev.arc\n    mAttrs={(0,0)(fillxfill) ty=BASE_APPLICATION fmt=OPAQUE}\n" \
              "    mActivityRecord=" FWT_APP "\n    mViewVisibility=0x0 mHaveFrame=true mObscured=false\n" \
              "    Frames: parent=[0,0][720,960] display=[0,0][720,960] frame=[0,0][720,960]\n" \
              "    isOnScreen=true\n    isVisible=true\n"
#define FWT_TREE "RequestedLayerState{cc SurfaceView[dev.arc/.Draw]#41 parentId=31 relativeParentId=21 z=-2}\n" \
                 "RequestedLayerState{VRI-dev.arc/.Draw#21 parentId=11}\n" \
                 "RequestedLayerState{Bounds for - dev.arc/.Draw#31 parentId=21}\n" \
                 "RequestedLayerState{a3 dev.arc/dev.arc.Draw#11 parentId=9}\n" \
                 "RequestedLayerState{" FWT_APP "#9 parentId=3}\n"
#define FWT_LEAF "RequestedLayerState{cc SurfaceView[dev.arc/dev.arc.Draw](BLAST)#44 parentId=41}"
#define FWT_W(s) fas_window(strcpy(buf,s),"dev.arc",&g)
#define FWT_L(s) fas_layer(strcpy(buf,s),&f,name,sizeof(name))
#define FWT_OK(test,label) sf_check((test),"fas.window",(label))
static void sf_fas_window_checks(void) {
  char buf[2048], name[256];
  struct fas_focus f, g;
  FWT_OK(FWT_W(FWT_D "isKeyguardShowing=false\nmObscuringWindow=null\n"),"默认屏、短类名");
  f = g;
  FWT_OK(FWT_W(FWT_D "mKeyguardShowing=false\nDisplay: mDisplayId=2\nmAwake=false") &&
         fas_same_focus(&f,&g),"副屏不串入主屏且身份可复制");
  g.task[0] = '8';
  FWT_OK(!fas_same_focus(&f,&g),"任务切换");
  FWT_OK(!FWT_W(FWT_D "isKeyguardShowing=true") && !FWT_W(FWT_D "isKeyguardShowing=false mScreenOnEarly=false"),"锁屏或熄屏");
  FWT_OK(!FWT_W(FWT_D "isKeyguardShowing=false\nmCurrentFocus=null"),"焦点冲突");
  FWT_OK(!FWT_W(FWT_D "isKeyguardShowing=false\nmTopFocusedDisplayId=2"),"非主显示聚焦");
  FWT_OK(!FWT_W(FWT_D "isKeyguardShowing=false\nmObscuringWindow=Window{d3 u0 Panel}"),"遮挡窗");
  FWT_OK(fas_visible(strcpy(buf,FWT_V),&f,765,10042),"同窗、同活动、同会话全屏");
  FWT_OK(!fas_visible(strcpy(buf,FWT_V),&f,76,10042) && !fas_visible(strcpy(buf,FWT_V),&f,765,10043),"PID 与 UID 精确匹配");
  FWT_OK(!fas_visible(strcpy(buf,"Window #0 Window{de u0 Panel}:\nmDisplayId=0 isVisible=true\n" FWT_V),&f,765,10042),"拒绝未知上层");
  FWT_OK(!fas_visible(strcpy(buf,FWT_V FWT_V),&f,765,10042),"拒绝重复窗口");
  FWT_OK(!fas_visible(strcpy(buf,FWT_V "    Frames: frame=[1,0][400,500]\n"),&f,765,10042),"同窗几何冲突");
  FWT_OK(!fas_visible(strcpy(buf,"Window #0 " FWT_WIN ":\n" FWT_V),&f,765,10042),"空窗不能借用后续身份");
  FWT_OK(!FWT_W(FWT_D) && !FWT_W(FWT_D "isKeyguardShowing=false mKeyguardShowing=true"),"缺失或冲突的锁屏信息");
  strcpy(buf,FWT_V); strstr(buf,"frame=[0,0]")[7] = '1';
  FWT_OK(!fas_visible(buf,&f,765,10042),"拒绝偏移小窗");
  FWT_OK(FWT_L("SurfaceView - dev.arc/.Draw#0\r\n") && !strcmp(name,"SurfaceView - dev.arc/.Draw#0"),"旧式裸层");
  FWT_OK(FWT_L("SurfaceView[dev.arc/.Draw]#5\nSurfaceView[dev.arc/dev.arc.Draw](BLAST)#6") &&
         !strcmp(name,"SurfaceView[dev.arc/dev.arc.Draw](BLAST)#6"),"同容器优先呈现层");
  FWT_OK(!FWT_L("SurfaceView[dev.arc.plus/.Draw]#1\nSurfaceView[dev.arc/.Drawing]#2\n--SurfaceView[dev.arc/.Draw]"),"拒绝前缀与选项");
  FWT_OK(!FWT_L("SurfaceView[dev.arc/.Draw]#3\nSurfaceView[dev.arc/.Draw]#4"),"不猜多个表面");
  FWT_OK(FWT_L(FWT_TREE FWT_LEAF) && !strcmp(name,FWT_LEAF),"完整查询名与无序父链");
  FWT_OK(!FWT_L(FWT_LEAF) && !FWT_L(FWT_TREE FWT_LEAF "\nRequestedLayerState{x#21 parentId=11}"),"断链与重复编号");
  FWT_OK(!fas_layer(strcpy(buf,FWT_TREE FWT_LEAF),&f,name,8) && !*name,"不返回截断名");
}
#undef FWT_OK
#undef FWT_L
#undef FWT_W
#undef FWT_LEAF
#undef FWT_TREE
#undef FWT_V
#undef FWT_D
#undef FWT_APP
#undef FWT_WIN
#endif
