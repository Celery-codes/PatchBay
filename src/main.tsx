import React from 'react'
import ReactDOM from 'react-dom/client'
import App from './App'
import { api } from './api'
import './styles.css'

window.patchbay = api

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
)
