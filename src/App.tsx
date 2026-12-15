import MainApp from './pages/MainApp'
import { useReadingSize } from './hooks/useReadingSize'

export default function App() {
  useReadingSize()
  return <MainApp />
}
