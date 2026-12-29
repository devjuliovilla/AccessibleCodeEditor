using Tienda.Dominio;

namespace Tienda.Datos;

public interface IRepositorio<T> where T : class, IEntidad
{
    T? Buscar(int id);
    Task<T?> BuscarAsync(int id);
    IEnumerable<T> Todos();
    void Guardar(T entidad);
}

public class RepositorioEnMemoria<T> : IRepositorio<T> where T : class, IEntidad
{
    private readonly Dictionary<int, T> _datos = new();

    public T? Buscar(int id) => _datos.TryGetValue(id, out var hallado) ? hallado : null;

    public Task<T?> BuscarAsync(int id) => Task.FromResult(Buscar(id));

    public IEnumerable<T> Todos() => _datos.Values.OrderBy(e => e.Nombre);

    public virtual void Guardar(T entidad)
    {
        _datos[entidad.Id] = entidad;
    }
}

public interface IRepositorioDeClientes : IRepositorio<Cliente>
{
    IReadOnlyList<Cliente> Activos();
}

public class RepositorioDeClientes : RepositorioEnMemoria<Cliente>, IRepositorioDeClientes
{
    public IReadOnlyList<Cliente> Activos() => Todos().Where(c => c.Activo).ToList();

    public override void Guardar(Cliente entidad)
    {
        entidad.Activo = true;
        base.Guardar(entidad);
    }
}
