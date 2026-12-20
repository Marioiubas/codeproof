


internal class HTMLLazyList(document: Document) : LazyList<HTMLElement> {
  override var modifier: Modifier = Modifier

  override val value = document.createElement("div") as HTMLDivElement

  private val processor = object : LazyListUpdateProcessor<HTMLElement, HTMLElement>() {
    override fun insertRows(index: Int, count: Int) {
    }

    override fun deleteRows(index: Int, count: Int) {
    }

    override fun setContent(view: HTMLElement, widget: Widget<HTMLElement>?) {
      if (widget != null) {
        view.appendChild(widget.value)
      }
    }
  }

  private val scrollProcessor = object : LazyListScrollProcessor() {
    override fun contentSize(): Int = processor.size

    override fun programmaticScroll(firstIndex: Int, animated: Boolean) {
      TODO("Not yet implemented")
    }
  }

}
