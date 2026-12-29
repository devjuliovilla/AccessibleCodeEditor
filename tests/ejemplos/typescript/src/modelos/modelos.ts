export interface Entidad {
  id: number;
  nombre: string;
}

export interface Ciudad {
  nombre: string;
}

export interface Direccion {
  calle: string;
  ciudad: Ciudad;
}

export interface Cliente extends Entidad {
  activo: boolean;
  direccion: Direccion;
  contacto?: { correo: string; nombre: string };
}

export class Producto implements Entidad {
  nombre = "";
  constructor(public id: number, public precio: number) {}
  describir(): string {
    return `${this.id} ${this.nombre}`;
  }
}

export type Linea = { producto: Producto; cantidad: number };

export enum Estado {
  Nuevo,
  Pagado,
}

export type Pedido = Entidad & {
  cliente: Cliente;
  lineas: Linea[];
  estado: Estado;
};
