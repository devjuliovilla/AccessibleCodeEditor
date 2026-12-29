import { Cliente } from "@/modelos";

export interface Avisador {
  enviar(cliente: Cliente, texto: string): void;
}

export class AvisadorPorCorreo implements Avisador {
  nombre = "correo";
  enviar(cliente: Cliente, texto: string): void {
    console.log(this.nombre, cliente.nombre, texto);
  }
}

export class AvisadorPorMensaje implements Avisador {
  nombre = "mensaje";
  enviar({ direccion: { ciudad } }: Cliente, texto: string): void {
    console.log(this.nombre, ciudad.nombre, texto);
  }
}

/** No es un avisador, pero sus métodos se llaman igual. */
export class Impresora {
  nombre = "";
  enviar(texto: string, copias = 1): void {
    console.log(texto, copias);
  }
  guardar(ruta: string): void {
    console.log(ruta);
  }
}

export const consola = {
  nombre: "consola",
  enviar(texto: string) {
    console.log(texto);
  },
};
