param nombre string

resource cuenta 'Microsoft.Storage/storageAccounts@2023-01-01' = { // Contrae aquí: 6 líneas
  name: nombre
  sku: { // Contrae aquí: 2 líneas
    name: 'Standard_LRS'
  }
  kind: 'StorageV2'
}
