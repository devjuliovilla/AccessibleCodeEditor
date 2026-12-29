import RepositorioDeClientes, { type Repositorio } from "../datos/repositorios";
import { Estado, type Cliente, type Pedido } from "../modelos";
import { Impresora, consola, type Avisador } from "./avisos";

export class ServicioDePedidos {
  private readonly impresora = new Impresora();

  constructor(
    private readonly pedidos: Repositorio<Pedido>,
    private readonly clientes: RepositorioDeClientes,
    private readonly avisador: Avisador,
  ) {}

  async pagar(id: number): Promise<Pedido | undefined> {
    const pedido = await this.pedidos.buscar(id);
    if (!pedido) {
      return undefined;
    }
    pedido.estado = Estado.Pagado;
    this.guardar(pedido);
    this.avisador.enviar(pedido.cliente, pedido.nombre);
    this.impresora.enviar(pedido.cliente.direccion.ciudad.nombre, 2);
    for (const linea of pedido.lineas) {
      this.impresora.enviar(linea.producto.nombre);
    }
    consola.enviar(consola.nombre);
    return pedido;
  }

  guardar(pedido: Pedido): void {
    this.pedidos.guardar(pedido);
    this.clientes.guardar(pedido.cliente);
  }

  ciudades(): string[] {
    return this.clientes
      .activos()
      .map((c) => c.direccion)
      .map((d) => d.ciudad.nombre);
  }

  total({ lineas }: Pedido): number {
    return lineas.reduce((suma, l) => suma + l.producto.precio * l.cantidad, 0);
  }

  correo(cliente: Cliente): string {
    const { contacto, nombre } = cliente;
    return contacto?.correo ?? contacto?.nombre ?? nombre;
  }
}
