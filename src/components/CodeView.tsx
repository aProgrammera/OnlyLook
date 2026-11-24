import { Breadcrumbs } from './Breadcrumbs'
import { EditorPane } from './EditorPane'
import { EmptyEditor } from './EmptyEditor'
import { HistoryPanel } from './HistoryPanel'
import { ReferencesPanel } from './ReferencesPanel'
import { TabBar } from './TabBar'
import { useEditorStore } from '@/store/editor'

export function CodeView() {
  const activeTabId = useEditorStore((state) => state.activeTabId)
  const hasTab = useEditorStore((state) =>
    state.tabs.some((tab) => tab.id === state.activeTabId)
  )
  return (
    <section className="code-view">
      <TabBar />
      {hasTab && activeTabId ? (
        <>
          <Breadcrumbs />
          <div className="editor-region">
            <EditorPane />
          </div>
        </>
      ) : (
        <EmptyEditor />
      )}
      <HistoryPanel />
      <ReferencesPanel />
    </section>
  )
}
