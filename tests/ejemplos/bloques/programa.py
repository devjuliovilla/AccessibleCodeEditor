class Pedido:  # Contrae aquí: 11 líneas
    def total(self):  # Contrae aquí: 4 líneas
        suma = 0
        for linea in self.lineas:  # Contrae aquí: 1 línea
            suma += linea.precio
        return suma

    def mover(  # Contrae aquí: 1 línea
        self,
        destino,
    ):
        self.destino = destino


precios = {  # Contrae aquí: 3 líneas
    "pan": 1,
    "leche": 2,
}
