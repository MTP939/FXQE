// fxqe 鸿蒙入口页：界面复用本机 HTTP 服务，逻辑与其它端一致
@Entry
@Component
struct Index {
  controller: WebviewController = new WebviewController()

  build() {
    Column() {
      Web({ src: 'http://127.0.0.1:8737/', controller: this.controller })
        .width('100%')
        .height('100%')
        .domStorageAccess(true)
        .javaScriptAccess(true)
        .onErrorReceive((e) => {
          console.error('fxqe web error: ' + JSON.stringify(e))
        })
    }
    .width('100%')
    .height('100%')
  }
}
