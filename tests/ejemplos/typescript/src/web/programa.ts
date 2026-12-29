import RepositorioClientes, { RepositorioEnMemoria } from "../datos/repositorios";
import { Articulo, type Cliente, type Pedido } from "@/modelos";
import * as avisos from "../servicios/avisos";
import { ServicioDePedidos } from "../servicios/pedidos";

const pedidos = new RepositorioEnMemoria<Pedido>();
const clientes = new RepositorioClientes();
const avisador: avisos.Avisador = new avisos.AvisadorPorCorreo();
const servicio = new ServicioDePedidos(pedidos, clientes, avisador);

const ana: Cliente = {
  id: 1,
  nombre: "Ana",
  activo: false,
  direccion: { calle: "Mayor", ciudad: { nombre: "Lima" } },
};
clientes.guardar(ana);
avisador.enviar(ana, ana.nombre);

const pan = new Articulo(1, 2);
pan.nombre = "Pan";
console.log(pan.describir());

servicio.pagar(1).then((pedido) => console.log(pedido?.cliente.nombre));

const crear = (nombre: string) => ({ nombre, fecha: { dia: 1 } });
console.log(crear("x").fecha.dia);
