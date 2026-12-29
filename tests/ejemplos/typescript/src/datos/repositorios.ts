import type { Cliente, Entidad } from "../modelos";

export interface Repositorio<T extends Entidad> {
  buscar(id: number): Promise<T | undefined>;
  todos(): T[];
  guardar(entidad: T): void;
}

export class RepositorioEnMemoria<T extends Entidad> implements Repositorio<T> {
  protected datos = new Map<number, T>();

  async buscar(id: number): Promise<T | undefined> {
    return this.datos.get(id);
  }

  todos(): T[] {
    return [...this.datos.values()];
  }

  guardar(entidad: T): void {
    this.datos.set(entidad.id, entidad);
  }
}

export default class RepositorioDeClientes extends RepositorioEnMemoria<Cliente> {
  activos(): Cliente[] {
    return this.todos().filter((c) => c.activo);
  }

  override guardar(entidad: Cliente): void {
    entidad.activo = true;
    super.guardar(entidad);
  }
}
