import { Breadcrumbs } from './Breadcrumbs'
import { EditorPane } from './EditorPane'
import { EmptyEditor } from './EmptyEditor'
import { HistoryPanel } from './HistoryPanel'
import { ReferencesPanel } from './ReferencesPanel'
import { TabBar } from './TabBar'
import { useEditorStore } from '@/store/editor'
import { useUiStore } from '@/store/ui'

export function CodeView() {
  const activeTabId = useEditorStore((state) => state.activeTabId)
  const hasTab = useEditorStore((state) =>
    state.tabs.some((tab) => tab.id === state.activeTabId)
  )
  const zenMode = useUiStore((state) => state.zenMode)
  return (
    <section className="code-view">
      {zenMode ? null : <TabBar />}
      {hasTab && activeTabId ? (
        <>
          {zenMode ? null : <Breadcrumbs />}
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
